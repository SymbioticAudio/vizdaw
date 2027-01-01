//! The list every menu and picker pops up (owner report 2026-12-02: a
//! port menu longer than the window could not be scrolled). It is never
//! larger than the window's inside less [`MARGIN`]; a longer one scrolls
//! with the wheel or trackpad, which never reach what is behind it, and
//! shows a thin thumb. It opens with its current row in view. Its rows
//! are all in the tree, in view or not: `ui.click` scrolls one into view
//! first (`Registry::record_popup`).
//!
//! Hang it with [`popup_anchor`]: kept inside the window by the same margin. A
//! submenu hung from a row (deferred, so the list never cuts it) goes with
//! the row as the list scrolls.

use std::cell::Cell;
use std::panic;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, DefiniteLength, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, Length, ParentElement, Pixels,
    Point, ScrollHandle, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Window,
    anchored, div, fill, point, px, rgb, size,
};

use crate::registry::{RegistryScope, SharedRegistry};

/// What a popup keeps free to the window's edges.
pub(crate) const MARGIN: f32 = 4.;
/// The thumb's width, and its least height.
const THUMB: (f32, f32) = (4., 16.);

/// Where a list hangs: at its parent's corner (or the position it is
/// given), kept inside the window.
pub(crate) fn popup_anchor() -> gpui::Anchored {
    anchored().snap_to_window_with_margin(px(MARGIN))
}

/// The list as `frame` draws it (its id, colours, border and padding),
/// its rows recorded in `scope`'s window.
pub(crate) fn popup_list(frame: Stateful<Div>, scope: &RegistryScope) -> PopupList {
    PopupList {
        id: "popup-list".into(),
        frame: Some(frame.occlude()),
        rows: vec![],
        current: None,
        beside: 0.,
        in_order: false,
        registry: scope.registry(),
    }
}

pub(crate) struct PopupList {
    id: ElementId,
    frame: Option<Stateful<Div>>,
    rows: Vec<AnyElement>,
    /// The row to open at.
    current: Option<usize>,
    beside: f32,
    in_order: bool,
    registry: SharedRegistry,
}

impl PopupList {
    /// The next row; the first `current` one is in view when the list
    /// opens.
    pub(crate) fn row(mut self, row: impl IntoElement, current: bool) -> Self {
        if current {
            self.current.get_or_insert(self.rows.len());
        }
        self.child(row)
    }

    /// Tells this list from another one in the same place (a picker whose
    /// neighbour opens in the same frame): each opens at its own row.
    pub(crate) fn key(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// `height` of the popup is not this list's (a search field over it).
    pub(crate) fn beside(mut self, height: f32) -> Self {
        self.beside = height;
        self
    }

    /// In the tree, the rows follow the row the list hangs from (Linux's
    /// menu bar), not the whole list around it.
    pub(crate) fn in_order(mut self) -> Self {
        self.in_order = true;
        self
    }
}

impl ParentElement for PopupList {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        // A row keeps its height: a column too short for its rows would
        // squeeze them (a separator to nothing) before it scrolls.
        self.rows.extend(
            elements
                .into_iter()
                .map(|e| div().flex_none().child(e).into_any_element()),
        );
    }
}

impl Styled for PopupList {
    fn style(&mut self) -> &mut StyleRefinement {
        // Taken only in the layout, after which nothing styles it.
        self.frame.as_mut().expect("a list not laid out").style()
    }
}

/// Kept while a list is drawn; one that opens again starts again.
#[derive(Clone, Default)]
struct Kept {
    scroll: ScrollHandle,
    /// The rows it was last placed for: the current one, and how many.
    placed: Rc<Cell<(Option<usize>, usize)>>,
    /// Where that put it: elsewhere, the user has scrolled.
    at: Rc<Cell<Point<Pixels>>>,
}

pub(crate) struct Laid {
    list: AnyElement,
    kept: Kept,
    /// It is being put at its current row.
    placing: bool,
}

impl Element for PopupList {
    type RequestLayoutState = Laid;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Laid) {
        let kept = window.with_optional_element_state(id, |kept, _| {
            let kept: Kept = kept.flatten().unwrap_or_default();
            (kept.clone(), Some(kept))
        });
        // Put at its current row as it opens, and again when its rows
        // change (a picker's ports, read as it opened) before the user
        // scrolls it.
        let rows = (self.current, self.rows.len());
        let placing = kept.placed.replace(rows) != rows && kept.scroll.offset() == kept.at.get();
        if placing && let Some(row) = self.current {
            kept.scroll.scroll_to_item(row);
        }
        let room = window.viewport_size();
        let edges = 2. * (px(MARGIN) + window.client_inset().unwrap_or(Pixels::ZERO));
        let wide = (room.width - edges).max(Pixels::ZERO);
        let tall = (room.height - edges - px(self.beside)).max(Pixels::ZERO);
        let mut list = self.frame.take().expect("laid out once");
        // A list smaller by itself stays so; none is kept larger.
        let rem = window.rem_size();
        let at_most = |l: Option<Length>, room: Pixels| match l {
            Some(Length::Definite(DefiniteLength::Absolute(a))) => a.to_pixels(rem).min(room),
            _ => room,
        };
        let (least, most) = {
            let style = list.style();
            (style.min_size.clone(), style.max_size.clone())
        };
        if least.width.is_some() {
            list = list.min_w(at_most(least.width, wide));
        }
        if least.height.is_some() {
            list = list.min_h(at_most(least.height, tall));
        }
        let mut list = list
            .flex_none()
            .max_w(at_most(most.width, wide))
            .max_h(at_most(most.height, tall))
            .overflow_x_hidden()
            .overflow_y_scroll()
            .track_scroll(&kept.scroll)
            .children(std::mem::take(&mut self.rows))
            .into_any_element();
        let laid = list.request_layout(window, cx);
        (
            laid,
            Laid {
                list,
                kept,
                placing,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) {
        let from = self.registry.borrow().elements().len();
        laid.list.prepaint(window, cx);
        if laid.placing {
            laid.kept.at.set(laid.kept.scroll.offset());
        }
        self.registry
            .borrow_mut()
            .record_popup(from, bounds, &laid.kept.scroll, self.in_order);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        laid.list.paint(window, cx);
        if let Some(thumb) = thumb(bounds, &laid.kept.scroll) {
            paint_thumb(thumb, window);
        }
    }
}

/// The thumb at the right of `bounds`, whose content `scroll` moves: where
/// the part in view is in the whole. None when all of it is in view.
pub(crate) fn thumb(bounds: Bounds<Pixels>, scroll: &ScrollHandle) -> Option<Bounds<Pixels>> {
    let more = scroll.max_offset().y;
    if more <= Pixels::ZERO {
        return None;
    }
    let track = bounds.size.height - px(4.);
    let tall = (track * (bounds.size.height / (bounds.size.height + more))).max(px(THUMB.1));
    let down = (track - tall) * (-scroll.offset().y / more);
    Some(Bounds::new(
        point(
            bounds.right() - px(THUMB.0 + 2.),
            bounds.top() + px(2.) + down,
        ),
        size(px(THUMB.0), tall),
    ))
}

pub(crate) fn paint_thumb(thumb: Bounds<Pixels>, window: &mut Window) {
    let colour = rgb(crate::transport_bar::colors::dim());
    window.paint_quad(fill(thumb, colour).corner_radii(px(THUMB.0 / 2.)));
}
