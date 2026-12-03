//! The Co-Producer badge (slice 10l Task 10; Swift `AppIcon`'s Co-Producer
//! mark): an icon in the theme's accent, after the name of a track or strip
//! Co-Producer added.

use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px, rgb};
use vizdaw_app::app_icon::AppIcon;

use crate::icons::{SMALL, icon};
use crate::registry::RegistryScope;
use crate::strip_palette;

/// The badge's side, in points.
pub const SIDE: f32 = SMALL;

/// What the badge says to assistive tools.
pub const LABEL: &str = "Added by Co-Producer";

/// The badge: a [`SIDE`] square holding the icon, recorded as an image
/// named [`LABEL`].
pub fn badge(scope: &mut RegistryScope) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .w(px(SIDE))
        .h(px(SIDE))
        .text_color(rgb(strip_palette::tokens().accent))
        .child(icon(scope, AppIcon::CoProducerBadge, SIDE))
        .child(scope.control("image", LABEL, true))
        .into_any_element()
}
