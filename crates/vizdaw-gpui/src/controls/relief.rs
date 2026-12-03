//! The layers a control is drawn in, and the theme's relief over them:
//! gradients, shadows and light edges (Swift `Relief`; ported from
//! symbiotic-design 0.2.3, MIT). A control lists its layers from the theme,
//! so tests read what is drawn without a renderer.

use gpui::{
    Background, BorderStyle, Bounds, Hsla, Pixels, Window, linear_color_stop, linear_gradient, px,
    quad, transparent_black,
};
use vizdaw_app::theme::{Color, Theme};

use crate::arrangement::colors;

/// One filled shape: a rectangle, or rounded by `radius` points, with a
/// border of a width and a colour inside its edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub bounds: Bounds<Pixels>,
    pub radius: f32,
    pub fill: Background,
    pub border: Option<(f32, Hsla)>,
}

/// A gradient from `from` at the top to `to` at the bottom.
pub fn down(from: Color, to: Color) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(colors::paint(from), 0.),
        linear_color_stop(colors::paint(to), 1.),
    )
}

/// The relief's highlight at the top, clear in the middle, its shadow at
/// the bottom. GPUI's gradients have two stops, so it takes two layers of
/// the whole shape, each clear over the other's half.
pub fn shade(bounds: Bounds<Pixels>, radius: f32, t: &Theme) -> [Layer; 2] {
    let light = colors::paint(t.relief.highlight);
    let dark = colors::paint(t.relief.shadow);
    let layer = |fill| Layer {
        bounds,
        radius,
        fill,
        border: None,
    };
    [
        layer(linear_gradient(
            180.,
            linear_color_stop(light, 0.),
            linear_color_stop(light.alpha(0.), 0.5),
        )),
        layer(linear_gradient(
            180.,
            linear_color_stop(dark.alpha(0.), 0.5),
            linear_color_stop(dark, 1.),
        )),
    ]
}

/// Paints `layers`, the first at the back.
pub fn paint(layers: &[Layer], window: &mut Window) {
    for l in layers {
        let (width, colour) = l.border.unwrap_or((0., transparent_black()));
        window.paint_quad(quad(
            l.bounds,
            px(l.radius),
            l.fill,
            px(width),
            colour,
            BorderStyle::Solid,
        ));
    }
}
