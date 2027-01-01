//! The count of hidden tracks above the track headers, "3 hidden, 1
//! soloed", and the list it opens: each hidden track with its kind, name,
//! S, M or a lock, and Show; then Show All Hidden Tracks. The count shows
//! while the shown sequence hides a track, since one that is soloed still
//! silences the tracks in sight.
//!
//! In the tree the count is a `menu` with its text as the label and "open"
//! or "closed" as its value. A row of the list is a `group` "Guitar DI,
//! soloed" that holds its `button` "Show Guitar DI". The list stays open
//! until nothing is hidden, Esc, or a click outside it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::hidden_tracks::{HiddenTrack, count_text};
use vizdaw_app::{commands, track_flags};

use crate::appearance::{ThemedCorners as _, current, legend_on};
use crate::icons::{SIZE, icon};
use crate::legend::Typed as _;
use crate::popup_list::{popup_anchor, popup_list};
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;
use crate::strip_palette::tokens;
use crate::track_headers::header_type;
use crate::transport_bar::colors;

/// The list's heading.
pub const HEADING: &str = "HIDDEN TRACKS";
const SHOW_ALL: &str = "track.show_all_hidden";
/// The list's width.
const LIST_WIDTH: f32 = 276.;
/// A track's row, its Show button and an S or M in it.
const ROW: f32 = 30.;
const SHOW: f32 = 21.;
const BADGE: f32 = 18.;

/// The hidden tracks, read before drawing.
pub struct HiddenState {
    pub count: String,
    pub rows: Vec<HiddenTrack>,
}

impl HiddenState {
    /// `None` while the shown sequence hides nothing.
    pub fn of(d: &DocumentModel) -> Option<Self> {
        let rows = d.hidden_rows();
        let count = count_text(&rows)?;
        Some(HiddenState { count, rows })
    }
}

/// The count's fill and ink: a button's, or a chosen one's while its list
/// is open.
pub fn count_colours(open: bool) -> (u32, u32) {
    if open {
        colors::chosen()
    } else {
        (colors::button(), colors::text())
    }
}

/// The count, in the band above the headers.
pub(crate) fn count(
    state: &HiddenState,
    open: bool,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let (fill, ink) = count_colours(open);
    let value = if open { "open" } else { "closed" };
    div()
        .id("hidden-count")
        .relative()
        .flex()
        .items_center()
        .gap(px(4.))
        .min_w_0()
        .h(px(BADGE))
        .px(px(5.))
        .round_sm()
        .type_size(header_type(current()).rows)
        .cursor_pointer()
        .bg(rgb(fill))
        .text_color(rgb(ink))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(state.count.clone()),
        )
        .child("\u{25BE}")
        .child(scope.control_with("menu", &state.count, true, Some(value), false))
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_hidden_list(cx);
        }))
        .into_any_element()
}

/// The open list and the backdrop that closes it, for the band's
/// `.relative()` element.
pub(crate) fn list(
    state: &HiddenState,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> [AnyElement; 2] {
    let size = window.viewport_size();
    let backdrop = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("hidden-list-backdrop")
                .w(size.width)
                .h(size.height)
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                    this.track_headers_mut().hidden_open = false;
                    cx.notify();
                })),
        ),
    )
    .with_priority(1);
    let mut ls = scope.container();
    let frame = div()
        .id("hidden-list")
        .flex()
        .flex_col()
        .w(px(LIST_WIDTH))
        .p(px(4.))
        .bg(rgb(colors::list()))
        .border_1()
        .border_color(colors::border())
        .round_md()
        .shadow_md()
        .text_color(rgb(colors::text()))
        .text_xs();
    let mut list = popup_list(frame, &ls).child(
        div()
            .relative()
            .px(px(8.))
            .pt(px(5.))
            .pb(px(2.))
            .legend_type(current().type_scale.caption, Some(FontWeight::SEMIBOLD))
            .text_color(rgb(colors::dim()))
            .child(HEADING)
            .child(ls.control("text", HEADING, true)),
    );
    for track in &state.rows {
        list = list.child(track_row(track, &mut ls, cx));
    }
    let title = core_control::registry::find(SHOW_ALL).map_or(SHOW_ALL, |c| c.title);
    list = list.child(crate::arrangement::menu_separator()).child(
        div()
            .id("show-all-hidden")
            .relative()
            .flex()
            .items_center()
            .h(px(23.))
            .pl(px(28.))
            .round_sm()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(colors::button())))
            .child(title)
            .child(ls.control("menuitem", title, true))
            .on_click(cx.listener(|this, _, _, cx| {
                // A refusal is the status line.
                this.with_model(cx, |d| commands::perform_from_menu(SHOW_ALL, d).ok());
                cx.notify();
            })),
    );
    let list = div()
        .absolute()
        .top_full()
        .left(px(6.))
        .pt(px(4.))
        .child(deferred(popup_anchor().child(list)).with_priority(2));
    [backdrop.into_any_element(), list.into_any_element()]
}

/// A hidden track's row.
fn track_row(
    t: &HiddenTrack,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let mut rs = scope.container();
    let (seq, lane) = (t.seq, t.lane);
    let badge = |letter: &'static str, fill: u32| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(BADGE))
            .round_sm()
            .type_size(header_type(current()).toggles)
            .bg(rgb(fill))
            .text_color(rgb(legend_on(current(), fill)))
            .child(letter)
    };
    div()
        .relative()
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(ROW))
        .pl(px(5.))
        .pr(px(8.))
        .child(rs.this("group", &t.label(), true))
        .child(icon(&rs, AppIcon::of_track(t.kind), SIZE))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(t.name.clone()),
        )
        .when(t.solo, |d| d.child(badge("S", tokens().state_solo)))
        .when(t.mute, |d| d.child(badge("M", tokens().state_mute)))
        .when(t.locked, |d| d.child(lock(SIZE, &mut rs)))
        .child(div().flex_1())
        .child(
            div()
                .id(("show-hidden", lane))
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .h(px(SHOW))
                .px(px(9.))
                .round_sm()
                .border_1()
                .border_color(colors::border())
                .bg(rgb(colors::button()))
                .cursor_pointer()
                .child("Show")
                .child(rs.control("button", &format!("Show {}", t.name), true))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.with_model(cx, |d| track_flags::show(seq, lane, d));
                    cx.notify();
                })),
        )
        .into_any_element()
}

/// The lock of a locked track, `size` square, in the text colour around it.
pub(crate) fn lock(size: f32, scope: &mut RegistryScope) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(icon(scope, AppIcon::Locked, size))
        .child(scope.control("image", "Locked", true))
        .into_any_element()
}

impl DocumentWindow {
    /// The count: opens its list, closing the column's other menus, or
    /// closes it.
    fn toggle_hidden_list(&mut self, cx: &mut Context<Self>) {
        let headers = self.track_headers_mut();
        let open = !headers.hidden_open;
        headers.close_menus();
        headers.hidden_open = open;
        cx.notify();
    }
}
