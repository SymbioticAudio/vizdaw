//! The list every menu and picker pops up (owner report 2026-12-02: a
//! port menu longer than the window could not be scrolled). It is never
//! larger than the window's inside less [`MARGIN`]; a longer one scrolls
//! with the wheel or trackpad, which never reach what is behind it, and
//! shows a thin thumb. It opens with its current row in view. Its rows
//! are all in the tree, in view or not: `ui.click` scrolls one into view
//! first (`Registry::record_popup`). Of a long list of [`LazyRow`]s only
//! the rows in view are made.
//!
//! Hang it with [`popup_anchor`]: kept inside the window by the same margin. A
//! submenu hung from a row (deferred, so the list never cuts it) goes with
//! the row as the list scrolls.

use std::cell::Cell;
use std::panic;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, DefiniteLength, Div, Element, ElementId,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, LayoutId, Length,
    ParentElement, Pixels, Point, ScrollHandle, SharedString, Size, Stateful,
    StatefulInteractiveElement, Style, StyleRefinement, Styled, Window, anchored, canvas, div,
    fill, point, px, rems, rgb, size,
};

use crate::registry::{RegistryScope, SharedRegistry};

/// What a popup keeps free to the window's edges.
pub(crate) const MARGIN: f32 = 4.;
/// The thumb's width, and its least height.
const THUMB: (f32, f32) = (4., 16.);
/// A list with more [`LazyRow`]s makes only those in view: more than the
/// tallest screen shows.
const MANY: usize = 60;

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
        lazy: 0,
        current: None,
        beside: 0.,
        in_order: false,
        placed: None,
        registry: scope.registry(),
    }
}

enum Row {
    Made(AnyElement),
    Lazy(LazyRow),
}

/// A row of one line in the extra small size, [`LazyRow::HEIGHT`] higher
/// than its text, which need not be made to know its place.
pub(crate) struct LazyRow {
    /// Its text: the row with the longest is as wide as the list.
    pub(crate) text: SharedString,
    /// Puts it in the tree.
    pub(crate) record: Box<dyn FnOnce(Bounds<Pixels>)>,
    pub(crate) make: Box<dyn FnOnce() -> AnyElement>,
}

impl LazyRow {
    /// Its padding above and below its text, in rems (`py_1`).
    const HEIGHT: f32 = 0.5;

    fn made(self) -> AnyElement {
        let record = self.record;
        div()
            .flex_none()
            .relative()
            .child((self.make)())
            .child(
                canvas(move |bounds, _, _| record(bounds), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .into_any_element()
    }
}

/// The rows as elements. Of many lazy ones only the widest is made now,
/// for the list's width; the others once they are in view.
fn elements(rows: Vec<Row>, lazy: usize, window: &Window) -> Vec<AnyElement> {
    if lazy <= MANY {
        let all = rows.into_iter().map(|r| match r {
            Row::Made(e) => e,
            Row::Lazy(r) => r.made(),
        });
        return all.collect();
    }
    let rem = window.rem_size();
    let mut style = window.text_style();
    style.font_size = rems(0.75).into();
    let size = style.font_size.to_pixels(rem);
    let line = style.line_height.to_pixels(size.into(), rem);
    let height = window.pixel_snap(line) + rem * LazyRow::HEIGHT;
    let wide = |r: &Row| match r {
        Row::Made(_) => Pixels::ZERO,
        Row::Lazy(r) => {
            let run = style.to_run(r.text.len());
            let system = window.text_system();
            system.layout_line(&r.text, size, &[run], None).width
        }
    };
    let mut widest = (0, Pixels::ZERO);
    for (i, row) in rows.iter().enumerate() {
        let width = wide(row);
        if width > widest.1 {
            widest = (i, width);
        }
    }
    let rows = rows.into_iter().enumerate().map(|(i, r)| match r {
        Row::Made(e) => e,
        Row::Lazy(r) if i == widest.0 => r.made(),
        Row::Lazy(r) => Unmade {
            row: Some(r),
            made: None,
            height,
        }
        .into_any_element(),
    });
    rows.collect()
}

/// The place of a [`LazyRow`], which is made when it is in view.
struct Unmade {
    row: Option<LazyRow>,
    made: Option<AnyElement>,
    height: Pixels,
}

impl Element for Unmade {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.height = self.height.into();
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(row) = self.row.take() else {
            return;
        };
        (row.record)(bounds);
        if !bounds.intersects(&window.content_mask().bounds) {
            return;
        }
        let Size { width, height } = bounds.size;
        let made = div().w(width).h(height).flex().flex_col();
        let mut made = made.child((row.make)()).into_any_element();
        let room = bounds.size.map(AvailableSpace::Definite);
        made.prepaint_as_root(bounds.origin, room, window, cx);
        self.made = Some(made);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(made) = &mut self.made {
            made.paint(window, cx);
        }
    }
}

pub(crate) struct PopupList {
    id: ElementId,
    frame: Option<Stateful<Div>>,
    rows: Vec<Row>,
    /// How many of them are lazy.
    lazy: usize,
    /// The row to open at.
    current: Option<usize>,
    beside: f32,
    in_order: bool,
    placed: Option<Box<dyn FnOnce(Bounds<Pixels>)>>,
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

    /// [`row`](Self::row) for one that is made only when it is in view, in
    /// a list with many.
    pub(crate) fn lazy_row(mut self, row: LazyRow, current: bool) -> Self {
        if current {
            self.current.get_or_insert(self.rows.len());
        }
        self.lazy += 1;
        self.rows.push(Row::Lazy(row));
        self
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

    /// Tells `placed` where the list is, before its rows are placed.
    pub(crate) fn on_placed(mut self, placed: impl FnOnce(Bounds<Pixels>) + 'static) -> Self {
        self.placed = Some(Box::new(placed));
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
                .map(|e| Row::Made(div().flex_none().child(e).into_any_element())),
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
        let rows = elements(std::mem::take(&mut self.rows), self.lazy, window);
        let mut list = list
            .flex_none()
            .max_w(at_most(most.width, wide))
            .max_h(at_most(most.height, tall))
            .overflow_x_hidden()
            .overflow_y_scroll()
            .track_scroll(&kept.scroll)
            .children(rows)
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
        if let Some(placed) = self.placed.take() {
            placed(bounds);
        }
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
