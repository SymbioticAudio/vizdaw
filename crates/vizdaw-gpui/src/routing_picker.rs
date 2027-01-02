//! The track header's routing row and its two pickers (slice 10h Task 5;
//! Swift `E/LaneHeaderView.swift:219-224,312-322,474-543`).
//!
//! The row shows [`routing_text`] in one line, truncated at its tail: "→
//! <output>" for an audio track, "▾ <destination>" for a MIDI or
//! instrument track. It is recorded as a `menu` "Output of <track>" or
//! "Destination of <track>", with the text as its value. A click selects
//! the track, as the input row's does, and opens the output or the
//! destination picker; under the control channel it opens too (Ruling 6).
//!
//! The picker reads its rows once, as it opens ([`output_menu`] or
//! [`destination_menu`]), and keeps them in
//! `TrackHeaders::routing_picker` (Ruling 5): a redraw reads nothing. A
//! pick runs [`track_routing::pick`] on the document of the window that
//! drew it, which checks the pick against the session as it is then. The
//! list is the input picker's popup with this row type.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, rgb,
};
use vizdaw_app::track_routing::{
    self, RoutingPick, RoutingRow, destination_menu, output_menu, routing_text,
};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::control;
use crate::input_picker::{self, ChooseAt, Close, Item};
use crate::legend::Typed as _;
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;
use crate::track_headers::{at, header_type, place};
use crate::transport_bar::colors;

/// The routing row's label: "Output of <track>" for an audio track,
/// else "Destination of <track>".
pub fn routing_label(lane: &LaneRow) -> String {
    if lane.kind == TrackKindRow::Audio {
        format!("Output of {}", lane.name)
    } else {
        destination_label(&lane.name)
    }
}

/// "Destination of <track>": the track header's row and the left strip's
/// name.
pub fn destination_label(track: &str) -> String {
    format!("Destination of {track}")
}

/// Track `lane`'s routing row, with its picker's list when `open` holds
/// the rows it read as it opened.
pub(crate) fn routing_row(
    lane: &LaneRow,
    open: Option<&[RoutingRow]>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let id = lane.id;
    let text = routing_text(lane);
    let label = routing_label(lane);
    let mut row = at(place::DESTINATION)
        .id(("track-routing", id))
        .flex()
        .items_center()
        .cursor_pointer()
        .type_size(header_type(crate::appearance::current()).rows)
        .text_color(rgb(colors::dim()))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text.clone()),
        )
        .child(scope.control_with("menu", &label, true, Some(&text), false))
        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
            // Swift: the press selects the track too, then the menu opens.
            cx.stop_propagation();
            if !control::is_channel_click() {
                let m = e.modifiers();
                let extend = m.shift || m.secondary(cx);
                this.select_track(id, extend, cx);
            }
            this.toggle_routing_picker(id, cx);
        }));
    if let Some(rows) = open {
        row = row.children(popup(id, rows, scope, window, cx));
    }
    row.into_any_element()
}

/// The open picker's list, on the input picker's popup.
fn popup(
    lane: u64,
    rows: &[RoutingRow],
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let weak = cx.entity().downgrade();
    let closing = weak.clone();
    let close: Close = Rc::new(move |_, cx| {
        closing
            .update(cx, |this, cx| {
                this.track_headers_mut().routing_picker = None;
                cx.notify();
            })
            .ok();
    });
    let choose = Rc::new(move |pick: &RoutingPick, _: &mut Window, cx: &mut App| {
        weak.update(cx, |this, cx| this.pick_routing(lane, pick, cx))
            .ok();
    });
    rows_popup("routing-picker", rows, scope, window, close, choose)
}

/// What a routing picker calls with the pick made.
pub(crate) type ChoosePick = Rc<dyn Fn(&RoutingPick, &mut Window, &mut App)>;

/// A routing picker's list for any owner: `rows` on the input picker's
/// popup (a title, a separator or a disabled row picks nothing); a pick
/// closes the list, then calls `choose` with it.
pub(crate) fn rows_popup(
    id: &'static str,
    rows: &[RoutingRow],
    scope: &mut RegistryScope,
    window: &Window,
    close: Close,
    choose: ChoosePick,
) -> Vec<AnyElement> {
    let items = rows
        .iter()
        .map(|r| match r {
            RoutingRow::Choice { title, checked, .. } => Item::Choice {
                title: title.clone(),
                checked: *checked,
            },
            RoutingRow::Disabled(t) => Item::Disabled(t.clone()),
            RoutingRow::Title(t) => Item::Title(t.clone()),
            RoutingRow::Separator => Item::Separator,
        })
        .collect();
    let picks: Rc<Vec<Option<RoutingPick>>> = Rc::new(
        rows.iter()
            .map(|r| match r {
                RoutingRow::Choice { pick, .. } => Some(pick.clone()),
                _ => None,
            })
            .collect(),
    );
    let at: ChooseAt = Rc::new(move |n, window, cx| {
        if let Some(Some(pick)) = picks.get(n) {
            choose(pick, window, cx);
        }
    });
    input_picker::items_popup(id, items, scope, window, close, at)
}

impl DocumentWindow {
    /// Opens track `lane`'s output or destination picker, reading its rows
    /// now, once; or closes it when it is open. Opening closes the
    /// column's other menus (one picker per window).
    pub(crate) fn toggle_routing_picker(&mut self, lane: u64, cx: &mut Context<Self>) {
        if self
            .track_headers()
            .routing_picker
            .as_ref()
            .is_some_and(|(l, _)| *l == lane)
        {
            self.track_headers_mut().routing_picker = None;
            cx.notify();
            return;
        }
        let Some(row) = self.lane(lane, cx) else {
            return;
        };
        let rows = self.with_model(cx, |d| {
            if row.kind == TrackKindRow::Audio {
                output_menu(d, &row)
            } else {
                destination_menu(d, &row)
            }
        });
        let headers = self.track_headers_mut();
        headers.routing_picker = rows.map(|rows| (lane, rows));
        headers.input_picker = None;
        headers.add_menu_open = false;
        headers.menu = None;
        headers.hidden_open = false;
        cx.notify();
    }

    /// A routing picker's pick for track `lane` of the shown sequence, on
    /// this window's document (a refusal is the status line).
    pub(crate) fn pick_routing(&mut self, lane: u64, pick: &RoutingPick, cx: &mut Context<Self>) {
        self.with_model(cx, |d| {
            if let Some(seq) = d.selected_seq() {
                track_routing::pick(d, seq, lane, pick);
            }
        });
    }
}
