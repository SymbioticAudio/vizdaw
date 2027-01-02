//! The icons the windows draw (Swift `AppIcon.image`): the table's SVG
//! with the theme's stroke, tinted by GPUI in the text colour where it
//! stands. An icon is never a control and takes no place in the tree; the
//! registry notes which were drawn, where and in what colour, so a test
//! or `ui.tree` can tell without a screenshot.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    AnyElement, IntoElement, ParentElement, SharedString, Styled, TransformationMatrix, canvas,
    div, px, rgb,
};
use vizdaw_app::app_icon::AppIcon;

use crate::appearance;
use crate::registry::{DrawnIcon, RegistryScope};

/// An icon's side beside text or on a button.
pub const SIZE: f32 = 16.;
/// A menu's chevron and check mark.
pub const SMALL: f32 = 12.;
/// Above an empty pane's text.
pub const PLACEHOLDER: f32 = 40.;

/// What a button shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face<'a> {
    Text(&'a str),
    /// At [`SIZE`].
    Icon(AppIcon),
}

impl Face<'_> {
    pub(crate) fn element(self, scope: &RegistryScope) -> AnyElement {
        match self {
            Face::Text(text) => text.to_owned().into_any_element(),
            Face::Icon(i) => icon(scope, i, SIZE).into_any_element(),
        }
    }
}

/// An SVG and its key in the window's atlas.
pub(crate) type Svg = (SharedString, Arc<[u8]>);

/// What the Step Editor shows until its own icons are drawn: words, and
/// the nearest icon there is. An icon that comes goes in here, and
/// nowhere else.
pub(crate) mod steps {
    use super::{AppIcon, Face};

    /// Over "No pattern here".
    pub const EDITOR: AppIcon = AppIcon::DrumGrid;
    pub const SPREAD: Face = Face::Text("Spread");
    pub const TURN: Face = Face::Text("Turn");
    pub const REPEATS: Face = Face::Text("Repeats");
}

thread_local! {
    /// What [`svg_for`] answered, by icon, size (its bits) and theme.
    static SVGS: RefCell<HashMap<(AppIcon, u32, usize), Svg>> = RefCell::default();
}

/// The SVG drawn at `size` in the current theme, with its atlas key.
/// Cached. The atlas keeps one tile a key, so the key names all that
/// changes the bytes: the icon itself (two icons may share a role), the
/// size and the theme's stroke.
pub fn svg_for(icon: AppIcon, size: f32) -> Svg {
    let at = (icon, size.to_bits(), appearance::current_index());
    SVGS.with_borrow_mut(|svgs| {
        svgs.entry(at)
            .or_insert_with(|| {
                let stroke = appearance::current().icon_stroke.width(size);
                (
                    format!("icon:{icon:?}:{size}:{stroke}").into(),
                    icon.svg(size, stroke).into_bytes().into(),
                )
            })
            .clone()
    })
}

/// The big icon over an empty state's title (Swift
/// `ContentUnavailableView`'s image): `PLACEHOLDER` square, in `colour`.
pub fn placeholder(scope: &RegistryScope, icon_case: AppIcon, colour: u32) -> impl IntoElement {
    div()
        .flex_none()
        .text_color(rgb(colour))
        .child(icon(scope, icon_case, PLACEHOLDER))
}

/// `icon` as a `size` square that doesn't shrink, in the text colour where
/// it is drawn.
pub fn icon(scope: &RegistryScope, icon: AppIcon, size: f32) -> impl IntoElement + use<> {
    let registry = scope.registry();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let color = window.text_style().color;
            registry.borrow_mut().record_icon(DrawnIcon {
                icon,
                bounds,
                color,
            });
            let (key, svg) = svg_for(icon, size);
            // One that can't be drawn leaves its square blank; the
            // control keeps its name.
            let _ = window.paint_svg(
                bounds,
                key,
                Some(&svg),
                TransformationMatrix::unit(),
                color,
                cx,
            );
        },
    )
    .flex_none()
    .size(px(size))
}

/// A menu row's picture, `SIZE` square and drawn in the row's text colour
/// (so a disabled row's is disabled too).
pub(crate) fn menu_icon(scope: &RegistryScope, picture: AppIcon) -> impl IntoElement + use<> {
    div().flex_none().child(icon(scope, picture, SIZE))
}

/// The check mark's column in a menu where some row has a picture: `SMALL`
/// wide whether or not the row is checked, so every picture starts at one
/// x. `mark` is what draws the mark, if the row is checked.
pub(crate) fn check_slot(mark: Option<AnyElement>) -> impl IntoElement {
    div().flex_none().w(px(SMALL)).children(mark)
}
