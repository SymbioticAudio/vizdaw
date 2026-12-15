//! The Co-Producer mark on a track header or mixer strip (spec §8 A and D):
//! an accent edge down the left and a "Co-Producer" label, an icon and text
//! on an accent-filled pill, whose tooltip and screen-reader name explain
//! it. Every colour is the theme's accent.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ElementId, InteractiveElement, IntoElement, ParentElement, Styled, div, px, rgb,
};
use vizdaw_app::app_icon::AppIcon;

use crate::icons::icon;
use crate::registry::RegistryScope;
use crate::sheet_host::with_help;
use crate::strip_palette;

/// The label's text on its pill.
pub const PILL_TEXT: &str = "Co-Producer";
/// The first line of its explanation, and its name.
pub const LABEL: &str = "Made by Co-Producer";
/// The second line.
pub const EXPLANATION: &str = "Co-Producer can edit this track without asking; it asks before deleting anything. Choose Make Mine to take it over.";
/// The accent edge down the left of a header or strip, in points.
pub const EDGE_WIDTH: f32 = 4.0;
/// What the edge is recorded as.
pub const EDGE_LABEL: &str = "Co-Producer edge";

/// The compact label's width, in points.
pub const COMPACT_WIDTH: f32 = 18.;

/// The icon's side on the pill, in points.
const ICON_SIDE: f32 = 10.;

/// The label's screen-reader name.
pub fn spoken() -> String {
    format!("{LABEL}. {EXPLANATION}")
}

/// The label: the icon and [`PILL_TEXT`] on an accent pill, with the
/// explanation as its tooltip.
pub fn label(scope: &mut RegistryScope) -> AnyElement {
    pill(scope, false)
}

/// The label for a narrow place (a track header): the icon alone on an
/// [`COMPACT_WIDTH`]-wide accent pill; same tooltip and name.
pub fn compact_label(scope: &mut RegistryScope) -> AnyElement {
    pill(scope, true)
}

fn pill(scope: &mut RegistryScope, compact: bool) -> AnyElement {
    let t = strip_palette::tokens();
    let help = format!("{LABEL}\n{EXPLANATION}");
    let id = ElementId::Name(format!("co-producer-label:{:?}", scope.path()).into());
    let pill = div()
        .id(id)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .h(px(14.))
        .rounded(px(7.))
        .bg(rgb(t.accent))
        .text_color(rgb(t.on_accent))
        .text_size(px(9.))
        .whitespace_nowrap()
        .when(compact, |d| d.w(px(COMPACT_WIDTH)))
        .when(!compact, |d| d.px(px(6.)))
        .child(icon(scope, AppIcon::CoProducerBadge, ICON_SIDE))
        .when(!compact, |d| d.child(PILL_TEXT))
        .child(scope.control_with("image", &spoken(), true, Some(&help), false));
    with_help(pill, help).into_any_element()
}

/// The edge: an [`EDGE_WIDTH`]-wide accent bar down the left of its
/// parent, which must be positioned.
pub fn edge(scope: &mut RegistryScope) -> AnyElement {
    div()
        .absolute()
        .left_0()
        .top_0()
        .h_full()
        .w(px(EDGE_WIDTH))
        .bg(rgb(strip_palette::tokens().accent))
        .child(scope.control("image", EDGE_LABEL, true))
        .into_any_element()
}
