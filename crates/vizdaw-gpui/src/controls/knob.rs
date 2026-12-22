//! The knob (Swift `Knob`, `KnobDrawing`, `KnobGeometry`; ported from
//! symbiotic-design 0.2.3, MIT): skirt, the track and value arc in the
//! skirt band from the origin (the centre for a pan), the cap and its
//! indicator. Where the theme's skirt is knurled there is no arc: the
//! value is the indicator's, on a cap in the function's colour. Drag up or
//! down (⌥ fine), 200 points for the whole range; double-click for the
//! reset (centre, 0 dB); Up/Right and Down/Left (⇧ ×10) when focused.

use std::sync::OnceLock;

use gpui::{
    AnyElement, App, Bounds, IntoElement, LineCap, ParentElement, PathBuilder, PathStyle, Pixels,
    Point, Rgba, StrokeOptions, Styled, TransformationMatrix, Window, canvas, div, point, px,
};
use vizdaw_app::mixer::gesture::DRAG_TRAVEL;
use vizdaw_app::theme::{KnobFinish, KnobSkirt, Theme};

use super::relief::{self, Layer};
use super::{ControlBinding, StepKeys, drag_state, drag_surface, has_focus};
use crate::appearance::current;
use crate::arrangement::colors;
use crate::controls::fader::ring;
use crate::icons::Svg;
use crate::registry::RegistryScope;

/// The knob's sweep in degrees, 7:30 to 4:30.
pub const SWEEP: f64 = 270.;
/// The least hit size each way (Swift `ControlMetrics.minimumHit`).
pub const MINIMUM_HIT: f64 = 24.;

/// The three knob sizes (Swift `KnobSize`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobSize {
    Small,
    Medium,
    Large,
}

impl KnobSize {
    /// The skirt's diameter: 28, 38, 48.
    pub fn diameter(self) -> f64 {
        match self {
            KnobSize::Small => 28.,
            KnobSize::Medium => 38.,
            KnobSize::Large => 48.,
        }
    }

    /// The cap's diameter as a part of the skirt's.
    pub fn cap_ratio(self) -> f64 {
        match self {
            KnobSize::Small | KnobSize::Medium => 10.5 / 17.,
            KnobSize::Large => 23. / 34.,
        }
    }

    /// The hit frame, each way: the diameter, at least 24.
    pub fn hit(self) -> f64 {
        self.diameter().max(MINIMUM_HIT)
    }

    /// The cap's diameter.
    fn cap(self) -> f64 {
        self.diameter() * self.cap_ratio()
    }

    /// The skirt band: the ring between the cap and the skirt's edge.
    fn band(self) -> f64 {
        (self.diameter() - self.cap()) / 2.
    }
}

/// The pointer angle (degrees from 3 o'clock, counter-clockwise) of
/// position `v`: 225 at 0, −45 at 1.
pub fn angle(v: f64) -> f64 {
    let v = if v.is_nan() { 0. } else { v.clamp(0., 1.) };
    225. - SWEEP * v
}

/// What a knob is drawn with beside its value, about its centre.
pub struct KnobFace {
    pub skirt: Vec<Layer>,
    /// The skirt has its teeth ([`knurls`]).
    pub knurled: bool,
    /// The track and the value arc show in the skirt band.
    pub arc: bool,
    pub cap: Vec<Layer>,
}

/// A knob for `function` (its colour) in theme `t`. The relief lies over it
/// where the theme's knobs are shaded.
pub fn face(size: KnobSize, function: Rgba, t: &Theme) -> KnobFace {
    let shaded = t.knob_finish == KnobFinish::Shaded && t.has_relief();
    let knurled = t.styles.knob_skirt == KnobSkirt::Knurled;
    let disc = |across: f64, fill| Layer {
        bounds: circle(Point::default(), across / 2.),
        radius: (across / 2.) as f32,
        fill,
        border: None,
    };
    let mut skirt = vec![disc(size.diameter(), colors::paint(t.knob.skirt).into())];
    let body = if knurled {
        function.into()
    } else {
        colors::paint(t.knob.cap).into()
    };
    let mut cap = vec![disc(size.cap(), body)];
    if shaded {
        skirt.extend(relief::shade(skirt[0].bounds, skirt[0].radius, t));
        let shine = relief::down(t.relief.cap_top, t.relief.cap_bottom);
        cap.push(Layer {
            border: Some((0.75, colors::paint(t.relief.shadow))),
            ..disc(size.cap(), shine)
        });
    }
    KnobFace {
        skirt,
        knurled: knurled && shaded,
        arc: !knurled,
        cap,
    }
}

/// The skirt's 48 teeth as two masks of the skirt's size, the light ones
/// and the dark ones in turn: each its key in the window's atlas and its
/// SVG. Made once a size.
pub fn knurls(size: KnobSize) -> &'static [Svg; 2] {
    static MADE: [OnceLock<[Svg; 2]>; 3] = [const { OnceLock::new() }; 3];
    MADE[size as usize].get_or_init(|| {
        let d = size.diameter();
        let (inner, outer) = (d / 2. - 0.15 * size.band(), d / 2. - 0.25);
        [0, 1].map(|first| {
            let lines: String = (first..48)
                .step_by(2)
                .map(|i| {
                    let (sin, cos) = (f64::from(i) * 7.5).to_radians().sin_cos();
                    let at = |r: f64| format!("{:.3} {:.3}", d / 2. + r * cos, d / 2. - r * sin);
                    format!("M{}L{}", at(inner), at(outer))
                })
                .collect();
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {d} {d}\" \
                 width=\"{d}\" height=\"{d}\">\
                 <path d=\"{lines}\" stroke=\"black\" stroke-width=\"0.75\"/></svg>"
            );
            (
                format!("knurls:{d}:{first}").into(),
                svg.into_bytes().into(),
            )
        })
    })
}

/// The indicator at position `value`: a line from the first point to the
/// second about the knob's centre, and its width. With its round ends it is
/// 0.42 of the cap long, its middle 0.25 of the cap from the centre.
pub fn indicator(size: KnobSize, value: f64) -> (Point<f64>, Point<f64>, f64) {
    let width = (0.07 * size.diameter()).max(2.);
    let (middle, half) = (0.25 * size.cap(), (0.42 * size.cap() - width) / 2.);
    let (sin, cos) = angle(value).to_radians().sin_cos();
    let at = |r: f64| point(r * cos, -r * sin);
    (at(middle - half), at(middle + half), width)
}

/// Knob `b` of `size`, its value arc (or its cap, where the skirt is
/// knurled) in `function`, the arc from `origin` (0, or 0.5 for a pan).
pub fn knob(
    b: &ControlBinding,
    size: KnobSize,
    function: Rgba,
    origin: f64,
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = drag_state(b, window, cx);
    let focused = has_focus(&state, window, cx);
    let side = size.hit();
    let drawing = Drawing {
        value: b.position,
        origin,
        size,
        function,
        focused,
        touched: b.touched,
    };
    let surface = div()
        .relative()
        .flex_none()
        .w(px(side as f32))
        .h(px(side as f32))
        .opacity(if b.enabled { 1. } else { 0.45 })
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| drawing.paint(bounds, window, cx),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    drag_surface(surface, b, DRAG_TRAVEL, StepKeys::All, &state, cx)
        .child(scope.control_with("slider", &b.label, b.enabled, Some(&b.value), focused))
        .into_any_element()
}

/// A knob's face alone, at `value` from `origin` (0–1): what it holds and
/// how it is dragged are the caller's.
pub fn plain_knob(
    value: f64,
    origin: f64,
    size: KnobSize,
    function: Rgba,
    focused: bool,
) -> AnyElement {
    let drawing = Drawing {
        value,
        origin,
        size,
        function,
        focused,
        touched: false,
    };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| drawing.paint(bounds, window, cx),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

struct Drawing {
    value: f64,
    origin: f64,
    size: KnobSize,
    function: Rgba,
    focused: bool,
    touched: bool,
}

fn at(c: Point<Pixels>, r: f64, degrees: f64) -> Point<Pixels> {
    let a = degrees.to_radians();
    point(
        c.x + px((r * a.cos()) as f32),
        c.y - px((r * a.sin()) as f32),
    )
}

fn circle(c: Point<Pixels>, r: f64) -> Bounds<Pixels> {
    Bounds::new(
        point(c.x - px(r as f32), c.y - px(r as f32)),
        gpui::size(px((2. * r) as f32), px((2. * r) as f32)),
    )
}

/// The arc from position `a` to `b` along the sweep, stroked `width`.
fn arc_path(c: Point<Pixels>, r: f64, a: f64, b: f64, width: f64) -> Option<gpui::Path> {
    let (a0, a1) = (angle(a), angle(b));
    let steps = (((a1 - a0).abs() / 4.) as usize + 1).max(2);
    let mut p = PathBuilder::stroke(px(width as f32));
    for i in 0..=steps {
        let pt = at(c, r, a0 + (a1 - a0) * i as f64 / steps as f64);
        if i == 0 {
            p.move_to(pt);
        } else {
            p.line_to(pt);
        }
    }
    p.build().ok()
}

impl Drawing {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
        let t = current();
        let c = bounds.center();
        let skirt_r = self.size.diameter() / 2.;
        let mut face = face(self.size, self.function, t);
        for l in face.skirt.iter_mut().chain(&mut face.cap) {
            l.bounds.origin += c;
        }
        relief::paint(&face.skirt, window);
        if face.knurled {
            let inks = [t.relief.highlight, t.relief.shadow];
            for ((key, svg), ink) in knurls(self.size).iter().zip(inks) {
                // Teeth that can't be drawn leave the skirt smooth.
                let _ = window.paint_svg(
                    circle(c, skirt_r),
                    key.clone(),
                    Some(svg),
                    TransformationMatrix::unit(),
                    colors::paint(ink),
                    cx,
                );
            }
        }
        if face.arc {
            self.paint_arc(c, t, window);
        }
        relief::paint(&face.cap, window);
        // The indicator: a capsule on the radius at the value's angle.
        let (from, to, line_width) = indicator(self.size, self.value);
        let on_cap = |p: Point<f64>| c + p.map(|v| px(v as f32));
        let mut ind = PathBuilder::default();
        ind.style = PathStyle::Stroke(StrokeOptions {
            line_width: line_width as f32,
            line_cap: LineCap::Round,
            ..Default::default()
        });
        ind.move_to(on_cap(from));
        ind.line_to(on_cap(to));
        if let Ok(path) = ind.build() {
            window.paint_path(path, colors::paint(t.knob.indicator));
        }
        if self.focused {
            window.paint_quad(ring(circle(c, skirt_r + 2.), (skirt_r + 2.) as f32));
        }
        if self.touched {
            window.paint_quad(ring(bounds, t.radius.s));
        }
    }

    /// The track and the value arc in the skirt band.
    fn paint_arc(&self, c: Point<Pixels>, t: &Theme, window: &mut Window) {
        let unit = |v: f64| if v.is_nan() { 0. } else { v.clamp(0., 1.) };
        let (v, o) = (unit(self.value), unit(self.origin));
        let band = self.size.band();
        let r = self.size.cap() / 2. + band / 2.;
        if let Some(track) = arc_path(c, r, 0., 1., 0.7 * band) {
            window.paint_path(track, colors::paint(t.knob.track));
        }
        let (from, to) = (o.min(v), o.max(v));
        if to > from
            && let Some(filled) = arc_path(c, r, from, to, 0.7 * band)
        {
            window.paint_path(filled, self.function);
        }
    }
}
