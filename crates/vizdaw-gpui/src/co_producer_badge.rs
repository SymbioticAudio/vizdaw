//! The Co-Producer badge (slice 10l Task 10; Swift `AppIcon`'s Co-Producer
//! mark): the owner's three-circle glyph, drawn as three outlined circles
//! in the theme's accent, after the name of a track or strip Co-Producer
//! added.

use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px, rgb};

use crate::registry::RegistryScope;
use crate::strip_palette;

/// The badge's side, in points.
pub const SIDE: f32 = 12.;

/// What the badge says to assistive tools.
pub const LABEL: &str = "Added by Co-Producer";

/// The glyph's circles, centre and radius: its 24-unit view box scaled by
/// 0.5 into [`SIDE`].
const CIRCLES: [(f32, f32); 3] = [(5.99, 4.485), (4.405, 7.465), (7.585, 7.465)];
const RADIUS: f32 = 2.39;

/// The badge: a [`SIDE`] square holding the three circles, recorded as an
/// image named [`LABEL`].
pub fn badge(scope: &mut RegistryScope) -> AnyElement {
    let accent = strip_palette::tokens().accent;
    let mut b = div().relative().flex_none().w(px(SIDE)).h(px(SIDE));
    for (cx, cy) in CIRCLES {
        b = b.child(
            div()
                .absolute()
                .left(px(cx - RADIUS))
                .top(px(cy - RADIUS))
                .w(px(RADIUS * 2.))
                .h(px(RADIUS * 2.))
                .rounded_full()
                .border_1()
                .border_color(rgb(accent)),
        );
    }
    b.child(scope.control("image", LABEL, true))
        .into_any_element()
}
