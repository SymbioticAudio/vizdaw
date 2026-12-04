//! A strip menu's face (Swift `StripMenuFace`): the current choice, an
//! optional colour dot before it (the automation mode's), and the menu
//! arrow; 24 points high, as wide as it is given. `menu` in the tree, its
//! value the face's text as given. The menu itself is the strip's to open.
//! A legend face (the group tag) draws its text as a strip legend: the
//! theme's label case and legend family.

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, Rgba,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::theme::TypeStyle;

use crate::appearance;
use crate::icons::{SMALL, icon};
use crate::legend::Typed;
use crate::registry::RegistryScope;
use crate::strip_palette::tokens;

/// The face's height (Swift `ControlMetrics.minimumHit`).
pub const HEIGHT: f64 = 24.;

/// The face of menu `label` showing `text`; a click calls `on_click` (not
/// while disabled).
pub fn menu_face(
    label: &str,
    text: &str,
    dot: Option<Rgba>,
    enabled: bool,
    scope: &mut RegistryScope,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    face(
        label,
        text,
        text.to_owned(),
        None,
        Look::Boxed(dot),
        enabled,
        scope,
        on_click,
    )
}

/// [`menu_face`] showing `text` as a strip legend (Swift `StripMenu` with
/// `stripLabel` and `stripLabelFont(type.caption)`): drawn in the theme's
/// label case and legend family; the tree keeps `text` as given.
pub fn legend_menu_face(
    label: &str,
    text: &str,
    dot: Option<Rgba>,
    enabled: bool,
    scope: &mut RegistryScope,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = appearance::current();
    let drawn = t.legend(text).into_owned();
    let caption = t.type_scale.caption;
    face(
        label,
        text,
        drawn,
        Some(caption),
        Look::Boxed(dot),
        enabled,
        scope,
        on_click,
    )
}

/// The height of [`legend_menu_line`]: a strip's name line.
pub const LINE_HEIGHT: f64 = 16.;

/// A strip's name as a menu (the left pane's MIDI strip: Swift's caption
/// style, centred): `text` as a strip legend, centred on a 16-point line
/// in `colour`, the menu arrow at its right end, no box. `menu` in the
/// tree, its value `text` as given.
pub fn legend_menu_line(
    label: &str,
    text: &str,
    colour: u32,
    scope: &mut RegistryScope,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = appearance::current();
    let drawn = t.legend(text).into_owned();
    let caption = t.type_scale.caption;
    face(
        label,
        text,
        drawn,
        Some(caption),
        Look::Line(colour),
        true,
        scope,
        on_click,
    )
}

/// How a face is drawn: boxed, with an optional dot, or a bare line in a
/// colour.
enum Look {
    Boxed(Option<Rgba>),
    Line(u32),
}

/// The face: `recorded` in the tree, `drawn` on screen, in `legend`'s
/// size and the legend family when given, else in the caption.
#[allow(clippy::too_many_arguments)]
fn face(
    label: &str,
    recorded: &str,
    drawn: String,
    legend: Option<TypeStyle>,
    look: Look,
    enabled: bool,
    scope: &mut RegistryScope,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let k = tokens();
    let caption = appearance::current().type_scale.caption;
    let (dot, colour, height) = match look {
        Look::Boxed(dot) => (dot, k.text_primary, HEIGHT),
        Look::Line(c) => (None, c, LINE_HEIGHT),
    };
    let boxed = matches!(look, Look::Boxed(_));
    let text = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(rgb(colour));
    // A line centres its text.
    let text = if boxed { text } else { text.text_center() };
    let text = match legend {
        Some(s) => text.legend_type(s, None),
        None => text,
    };
    let mut face = div()
        .id(ElementId::Name(format!("mixer-menu:{label}").into()))
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .px(px(4.))
        .type_size(caption)
        .opacity(if enabled { 1. } else { 0.45 })
        .children(dot.map(|c| div().flex_none().size(px(7.)).rounded_full().bg(c)))
        .child(text.child(drawn))
        .child(
            div()
                .flex_none()
                .text_color(rgb(k.text_secondary))
                .child(icon(scope, AppIcon::MenuDown, SMALL)),
        );
    if boxed {
        face = face
            .rounded(px(k.radius))
            .border_1()
            .border_color(k.separator)
            .bg(rgb(k.surface_inset));
    }
    if enabled {
        face = face
            .cursor_pointer()
            .on_click(move |_, window, cx| on_click(window, cx));
    }
    div()
        .relative()
        .w_full()
        .h(px(height as f32))
        .child(face)
        .child(scope.control_with("menu", label, enabled, Some(recorded), false))
        .into_any_element()
}
