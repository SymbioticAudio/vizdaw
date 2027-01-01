//! A menu with nested submenus (Swift's `NSMenu` with submenu items, as
//! the Strip Chart's row menu and the Modify panel's target pickers use):
//! a backdrop that closes it, and its list under its face (or at the
//! pointer). A submenu row shows a ▸ and opens its list beside it when
//! hovered or clicked, at its right or else at its left; submenus nest to
//! any depth, each list on the side its parent took if it can. A side has
//! room only where the list covers no menu that is open. A list with room on
//! neither side opens on a click only, under a heading that says which it is
//! ([`Beside`]). The rows are `menuitem` in the tree. It looks like the
//! mixer's menus (`mixer_view.rs`'s `menu_rows`).
//!
//! Show › (Help slice Task 9) draws a copy of an app menu with it: its
//! rows are [`CascadeEntry::Command`], drawn as the menu bar draws its
//! rows (title, keys, the highlighted one filled), under a
//! [`CascadeEntry::Heading`] naming the item's path.

use std::cell::{Cell, RefCell};
use std::panic;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement,
    Pixels, Point, StatefulInteractiveElement, Style, Styled, Window, anchored, deferred, div,
    point, px, rgb, size,
};

use vizdaw_app::app_icon::AppIcon;

use crate::appearance::ThemedCorners as _;
use crate::cut_text::CutText;
use crate::popup_list::{LazyRow, MARGIN, PopupList, popup_anchor};
use crate::registry::{Does, RegistryScope};
use crate::transport_bar::colors;

/// What a pick does.
pub(crate) type Pick = Rc<dyn Fn(&mut Window, &mut App)>;
/// What opening a submenu does, given its path.
pub(crate) type OnOpen = Rc<dyn Fn(Vec<usize>, &mut Window, &mut App)>;

/// The backdrop's side: larger than any window (`cascade` has no window
/// to measure).
const BACKDROP: f32 = 16_384.;

/// The most a list with [`CascadeEntry::Listed`] rows is wide.
const LISTED_WIDTH: f32 = 320.;

/// The height of the heading over a list that covers its menu.
const TITLE_HEIGHT: f32 = 24.;

/// One line of a cascading menu.
#[derive(Clone)]
pub(crate) enum CascadeEntry {
    Item {
        title: String,
        checked: bool,
        enabled: bool,
        /// A picture before the title.
        icon: Option<AppIcon>,
        pick: Pick,
    },
    Separator,
    Submenu {
        title: String,
        enabled: bool,
        /// Why a disabled submenu is (its help).
        help: Option<String>,
        items: Vec<CascadeEntry>,
    },
    /// An app menu's item, as the menu bar draws it: its keys at the
    /// right; `lit` fills it (Show › points at it). Recorded as running
    /// `command`.
    Command {
        title: String,
        keys: Option<String>,
        checked: Option<bool>,
        enabled: bool,
        lit: bool,
        command: &'static str,
        pick: Pick,
    },
    /// A row of a menu of the user's own names: one too long for the list
    /// ([`LISTED_WIDTH`]) is cut with an ellipsis, its help tip whole. In a list where a row
    /// can be checked, the titles of all rows start behind the checks, and
    /// its headings are section headings. Recorded as running `command`.
    Listed {
        title: String,
        /// None: it is no choice, and never checked.
        checked: Option<bool>,
        enabled: bool,
        command: &'static str,
        pick: Pick,
    },
    /// One of several of which one is checked: each row keeps the check's
    /// column, and one that cannot be picked says why (its help).
    Choice {
        /// Names the row whatever its place: a press on it is not another's
        /// when the rows change before the button is let go.
        id: gpui::ElementId,
        title: String,
        checked: bool,
        why_not: Option<String>,
        pick: Pick,
    },
    /// A line that names the menu and does nothing (recorded as `text`).
    Heading(String),
    /// A line that tells something and does nothing (recorded as `text`).
    Note(String),
}

impl CascadeEntry {
    /// An enabled, unchecked item.
    pub(crate) fn item(
        title: impl Into<String>,
        pick: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        CascadeEntry::Item {
            title: title.into(),
            checked: false,
            enabled: true,
            icon: None,
            pick: Rc::new(pick),
        }
    }

    /// The same item with `icon` before its title (no effect on any other
    /// line).
    pub(crate) fn with_icon(mut self, picture: AppIcon) -> Self {
        if let CascadeEntry::Item { icon, .. } = &mut self {
            *icon = Some(picture);
        }
        self
    }

    /// The same item checked when `on` (no effect on any other line).
    pub(crate) fn checked(mut self, on: bool) -> Self {
        if let CascadeEntry::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    /// The same item enabled only when `on` (no effect on any other line).
    pub(crate) fn enabled(mut self, on: bool) -> Self {
        if let CascadeEntry::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }

    /// An enabled submenu.
    pub(crate) fn submenu(title: impl Into<String>, items: Vec<CascadeEntry>) -> Self {
        CascadeEntry::Submenu {
            title: title.into(),
            enabled: true,
            help: None,
            items,
        }
    }
}

/// The callbacks every row shares.
#[derive(Clone)]
struct Handlers {
    on_open: OnOpen,
    on_close: Pick,
    /// The open path counts as clicked ([`cascade_shown`]).
    shown: bool,
    lists: Lists,
}

/// The side of its row that a list opens at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// Where a list is, and the side it took.
type Placed = (Bounds<Pixels>, Side);

/// Where the open lists are in this frame, the menu's own first, and the
/// side each took. A list is placed before those of its rows.
#[derive(Clone, Default)]
struct Lists(Rc<RefCell<Vec<Placed>>>);

impl Lists {
    /// The list `depth` submenus deep is at `bounds`.
    fn put(&self, depth: usize, bounds: Bounds<Pixels>, side: Side) {
        let mut all = self.0.borrow_mut();
        all.truncate(depth);
        all.push((bounds, side));
    }
}

/// What a click on a row that acts does: its `pick`, then `on_close`. Only
/// the first click of a multiple click: the later ones are meant for what
/// stood under the pointer before the list opened there.
fn picking(
    pick: Pick,
    handlers: &Handlers,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let close = handlers.on_close.clone();
    move |click, window, cx| {
        if click.click_count() <= 1 {
            pick(window, cx);
            close(window, cx);
        }
    }
}

/// The menu `entries` with the submenus along `open` (each depth's open
/// row) shown: a backdrop that closes it (`on_close`), then its list at
/// `at` (window) or under its face. Hovering or clicking a submenu row
/// opens it (`on_open` with its path); picking an item calls its `pick`,
/// then `on_close`.
pub(crate) fn cascade(
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    at: Option<Point<Pixels>>,
    on_open: OnOpen,
    on_close: Pick,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    let handlers = Handlers {
        on_open,
        on_close,
        shown: false,
        lists: Lists::default(),
    };
    placed(id, entries, open, at, false, None, handlers, scope)
}

/// [`cascade`] with `open` a path that the app opened itself, to show what
/// stands in it: each submenu along it counts as clicked, so it shows also
/// where it has room on neither side.
pub(crate) fn cascade_shown(
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    at: Option<Point<Pixels>>,
    on_open: OnOpen,
    on_close: Pick,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    let handlers = Handlers {
        on_open,
        on_close,
        shown: true,
        lists: Lists::default(),
    };
    placed(id, entries, open, at, false, None, handlers, scope)
}

/// [`cascade`] for a face at the foot of a pane: the list opens above its
/// face (so the pointer is not over a row when it opens), at most `tall`:
/// with more rows than fit there it would be pushed down over its face.
pub(crate) fn cascade_above(
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    tall: Option<Pixels>,
    on_open: OnOpen,
    on_close: Pick,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    let handlers = Handlers {
        on_open,
        on_close,
        shown: false,
        lists: Lists::default(),
    };
    placed(id, entries, open, None, true, tall, handlers, scope)
}

#[allow(clippy::too_many_arguments)]
fn placed(
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    at: Option<Point<Pixels>>,
    above: bool,
    tall: Option<Pixels>,
    handlers: Handlers,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    let closing = handlers.on_close.clone();
    let backdrop = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("cascade-menu-backdrop")
                .w(px(BACKDROP))
                .h(px(BACKDROP))
                .occlude()
                .on_any_mouse_down(move |_, window, cx| closing(window, cx)),
        ),
    )
    .with_priority(1)
    .into_any_element();
    let lists = handlers.lists.clone();
    let list = rows(id, entries, open, &[], &handlers, scope)
        .when_some(tall, |list, tall| list.max_h(tall))
        .on_placed(move |bounds| lists.put(0, bounds, Side::Right));
    let list = match at {
        Some(at) => deferred(popup_anchor().position(at).child(list))
            .with_priority(2)
            .into_any_element(),
        None if above => div()
            .absolute()
            .top_0()
            .left_0()
            .child(
                deferred(popup_anchor().anchor(gpui::Anchor::BottomLeft).child(list))
                    .with_priority(2),
            )
            .into_any_element(),
        None => div()
            .absolute()
            .top_full()
            .left_0()
            .child(deferred(popup_anchor().child(list)).with_priority(2))
            .into_any_element(),
    };
    vec![backdrop, list]
}

/// One list: `entries`, the submenu `open[0]` open (and its own along the
/// rest). `prefix` is this list's path.
fn rows(
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    prefix: &[usize],
    handlers: &Handlers,
    scope: &mut RegistryScope,
) -> PopupList {
    let mut list = crate::arrangement::menu_list(id, scope);
    // A menu with a picture keeps the check's column the same for every
    // row, so every picture starts at one x.
    let pictured = entries
        .iter()
        .any(|e| matches!(e, CascadeEntry::Item { icon: Some(_), .. }));
    // A copy of an app menu: its submenu rows look like its items.
    let app_menu = entries
        .iter()
        .any(|e| matches!(e, CascadeEntry::Command { .. }));
    let listed = entries
        .iter()
        .any(|e| matches!(e, CascadeEntry::Listed { .. }));
    let ticks = entries.iter().any(|e| {
        matches!(
            e,
            CascadeEntry::Listed {
                checked: Some(_),
                ..
            }
        )
    });
    if listed {
        list = list.max_w(px(LISTED_WIDTH));
    }
    let row_div = |row: usize, enabled: bool| {
        div()
            .id(("cascade-menu-item", row))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .px_3()
            .py_1()
            .text_xs()
            .when(enabled, |d| {
                d.cursor_pointer().hover(|s| s.bg(rgb(colors::button())))
            })
            .when(!enabled, |d| d.text_color(rgb(colors::disabled())))
    };
    for (row, entry) in entries.into_iter().enumerate() {
        match entry {
            CascadeEntry::Separator => list = list.child(crate::arrangement::menu_separator()),
            CascadeEntry::Heading(text) => {
                list = list.child(
                    div()
                        .relative()
                        .px_3()
                        .pt(px(2.))
                        .pb_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(colors::dim()))
                        .child(if ticks {
                            crate::appearance::current().heading(&text)
                        } else {
                            text.clone()
                        })
                        .child(scope.control("text", &text, true)),
                );
            }
            CascadeEntry::Note(text) => {
                list = list.child(
                    row_div(row, false)
                        .text_color(rgb(colors::dim()))
                        .when(ticks, |d| d.child(crate::icons::check_slot(None)))
                        .child(text.clone())
                        .child(scope.control("text", &text, true)),
                );
            }
            CascadeEntry::Listed {
                title,
                checked,
                enabled,
                command,
                pick,
            } => {
                let on = checked == Some(true);
                let does = Does::Command(command);
                let record = scope.recording("menuitem", title.clone(), enabled, on, does);
                let text = gpui::SharedString::from(title);
                let (name, picked) = (text.clone(), picking(pick, handlers));
                let make = move || {
                    let cut = CutText::default();
                    let mut el = row_div(row, enabled)
                        .when(ticks, |d| {
                            let mark = on.then(|| "\u{2713}".into_any_element());
                            d.child(crate::icons::check_slot(mark))
                        })
                        .child(cut.text(&name));
                    el = cut.with_help(el, &name);
                    if enabled {
                        el = el.on_click(picked);
                    }
                    el.into_any_element()
                };
                let row = LazyRow {
                    text,
                    record: Box::new(record),
                    make: Box::new(make),
                };
                list = list.lazy_row(row, on);
            }
            CascadeEntry::Command {
                title,
                keys,
                checked,
                enabled,
                lit,
                command,
                pick,
            } => {
                let mut el = crate::menu_bar::item_face(
                    ("cascade-menu-item", row),
                    &title,
                    checked,
                    keys,
                    enabled,
                    lit,
                )
                .child(scope.control_doing(
                    "menuitem",
                    &title,
                    enabled,
                    lit,
                    Some(Does::Command(command)),
                ));
                if enabled {
                    el = el.on_click(picking(pick, handlers));
                }
                list = list.row(el, lit);
            }
            CascadeEntry::Item {
                title,
                checked,
                enabled,
                icon,
                pick,
            } => {
                let mark = if checked { "\u{2713}" } else { "" }.to_owned();
                let mut el = row_div(row, enabled)
                    .when(!pictured, |d| d.child(mark.clone()))
                    .when(pictured, |d| {
                        d.child(crate::icons::check_slot(
                            checked.then(|| mark.clone().into_any_element()),
                        ))
                    })
                    .children(icon.map(|i| crate::icons::menu_icon(scope, i)))
                    .child(title.clone())
                    .child(scope.control_selected("menuitem", &title, enabled, None, checked));
                if enabled {
                    el = el.on_click(picking(pick, handlers));
                }
                list = list.row(el, checked);
            }
            CascadeEntry::Choice {
                id,
                title,
                checked,
                why_not,
                pick,
            } => {
                let (enabled, why) = (why_not.is_none(), why_not.as_deref());
                let mut el = row_div(row, enabled)
                    .child(crate::icons::check_slot(
                        checked.then(|| "\u{2713}".into_any_element()),
                    ))
                    .child(title.clone())
                    .child(scope.control_selected("menuitem", &title, enabled, why, checked));
                el.interactivity().element_id = Some(id);
                if let Some(why) = why_not {
                    el = crate::sheet_host::with_help(el, why);
                } else {
                    el = el.on_click(picking(pick, handlers));
                }
                list = list.row(el, checked);
            }
            CascadeEntry::Submenu {
                title,
                enabled,
                help,
                items,
            } => {
                let path: Vec<usize> = prefix.iter().copied().chain([row]).collect();
                let is_open = enabled && open.first() == Some(&row);
                let value = if enabled { None } else { help.as_deref() };
                let face = if app_menu {
                    crate::menu_bar::item_face(
                        ("cascade-menu-item", row),
                        &format!("{title} \u{25B8}"),
                        None,
                        None,
                        enabled,
                        false,
                    )
                } else {
                    row_div(row, enabled)
                        .when(ticks, |d| d.child(crate::icons::check_slot(None)))
                        .child(title.clone())
                        .child(div().flex_1())
                        .child(div().text_color(rgb(colors::dim())).child("\u{25B8}"))
                };
                let mut el =
                    face.child(scope.control_with("menuitem", &title, enabled, value, false));
                // Always taken, so no row's place in the tree depends on
                // which submenu is open.
                let inside = scope.container();
                if enabled {
                    let (clicked, hovered) = (handlers.on_open.clone(), handlers.on_open.clone());
                    let (a, b) = (path.clone(), path.clone());
                    let pinned = Pinned::default();
                    let pin = pinned.clone();
                    el = el
                        // The press is the row's, not the backdrop's.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |click, window, cx| {
                            // As in [`picking`].
                            if click.click_count() > 1 {
                                return;
                            }
                            pin.set();
                            clicked(a.clone(), window, cx);
                            window.refresh();
                        })
                        .on_hover(move |over, window, cx| {
                            if *over {
                                hovered(b.clone(), window, cx);
                            }
                        })
                        .child(Beside {
                            pinned,
                            list: is_open.then(|| Nested {
                                id,
                                title,
                                items,
                                open: open[1..].to_vec(),
                                path,
                                handlers: handlers.clone(),
                                scope: inside,
                            }),
                        });
                } else if let Some(help) = help {
                    el = crate::sheet_host::with_help(el, help);
                }
                list = list.child(el);
            }
        }
    }
    list
}

/// Whether a submenu was opened with a click, which a row's click sets and
/// [`Beside`] keeps from frame to frame.
#[derive(Clone, Default)]
struct Pinned(Rc<RefCell<Rc<Cell<bool>>>>);

impl Pinned {
    fn set(&self) {
        self.0.borrow().set(true);
    }
}

/// The list of an open submenu, not laid out yet.
struct Nested {
    id: &'static str,
    title: String,
    items: Vec<CascadeEntry>,
    /// The submenus open in it.
    open: Vec<usize>,
    path: Vec<usize>,
    handlers: Handlers,
    scope: RegistryScope,
}

impl Nested {
    fn list(&self, items: Vec<CascadeEntry>) -> PopupList {
        let mut scope = self.scope.clone();
        let (open, path) = (&self.open, &self.path);
        rows(self.id, items, open, path, &self.handlers, &mut scope)
    }

    /// The list as it hangs beside its row.
    fn beside(&self) -> AnyElement {
        let items = self.items.clone();
        self.list(items).into_any_element()
    }

    /// The list under its heading, which stays as the list scrolls.
    fn over(self) -> AnyElement {
        let heading = crate::appearance::current().heading(&self.title);
        let mut titles = self.scope.clone().container();
        let list = self
            .list(self.items.clone())
            .key("popup-list-over")
            .beside(TITLE_HEIGHT + 2.)
            .border_0()
            .pt_0()
            .shadow(vec![]);
        div()
            .id("cascade-menu-over")
            .occlude()
            .flex()
            .flex_col()
            .bg(rgb(colors::list()))
            .border_1()
            .border_color(colors::border())
            .round_md()
            .shadow_md()
            .text_color(rgb(colors::text()))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(TITLE_HEIGHT))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(colors::dim()))
                    .child(heading)
                    .child(titles.control("text", &self.title, true)),
            )
            .child(list)
            .into_any_element()
    }
}

/// Hangs the list of an open submenu beside its row, which it fills: on the
/// side the row's own list took (the menu's: the right), or on the other
/// where only that has room. A side where it would cover a menu that is open
/// has none. With room on neither side it shows only once its row was
/// clicked, and under a heading. It is in every submenu row, open or not, to know of the click
/// that opens it.
struct Beside {
    pinned: Pinned,
    list: Option<Nested>,
}

impl Element for Beside {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some("beside".into())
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
        let style = Style {
            position: gpui::Position::Absolute,
            inset: gpui::Edges::all(px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        row: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let kept = window.with_optional_element_state(id, |kept, _| {
            let kept: Rc<Cell<bool>> = kept.flatten().unwrap_or_default();
            (kept.clone(), Some(kept))
        });
        *self.pinned.0.borrow_mut() = kept.clone();
        let Some(nested) = self.list.take() else {
            kept.set(false);
            return;
        };
        if nested.handlers.shown {
            kept.set(true);
        }
        let any = || size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let mut list = nested.beside();
        let mut wants = list.layout_as_root(any(), window, cx);
        // Kept inside the window as [`popup_anchor`] keeps a list.
        let edge = window.client_inset().unwrap_or(Pixels::ZERO) + px(MARGIN);
        let room = window.viewport_size();
        let inside = |from: Pixels, long: Pixels, room: Pixels| {
            let mut at = from;
            if at + long > room {
                at = room - edge - long;
            }
            if at < Pixels::ZERO {
                at = edge;
            }
            from + (at - from).round()
        };
        let (lists, depth) = (nested.handlers.lists.clone(), nested.path.len());
        let first = lists.0.borrow().last().map_or(Side::Right, |l| l.1);
        let other = match first {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        let fits = |side: Side| {
            let left = match side {
                Side::Right => row.right(),
                Side::Left => row.left() - wants.width.ceil(),
            };
            if left < Pixels::ZERO || left + wants.width > room.width {
                return None;
            }
            let at = point(left, inside(row.top(), wants.height, room.height));
            // The row's own list only touches it. Lists side by side share
            // their edges.
            let takes = Bounds::new(at, wants).inset(px(2.));
            let all = lists.0.borrow();
            let covers = all.iter().rev().skip(1).any(|l| l.0.intersects(&takes));
            (!covers).then_some((at, side))
        };
        let (at, side) = match fits(first).or_else(|| fits(other)) {
            Some(place) => place,
            None if kept.get() => {
                list = nested.over();
                wants = list.layout_as_root(any(), window, cx);
                let at = point(
                    inside(row.right(), wants.width, room.width),
                    inside(row.top(), wants.height, room.height),
                );
                (at, first)
            }
            None => return,
        };
        lists.put(depth, Bounds::new(at, wants), side);
        window.defer_draw(list, at, 3, None);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        Bounds, Context, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
        ParentElement, Pixels, Render, ScrollDelta, ScrollEvent, Styled, TestAppContext,
        VisualTestContext, Window, div, point, px, size,
    };

    use super::{CascadeEntry, cascade, cascade_shown};
    use crate::registry::{Element, RegistryScope, SharedRegistry};

    /// "One" and "Two" each open a list of long names.
    struct SideHost {
        registry: SharedRegistry,
        open: Vec<usize>,
        /// How many names each list has.
        names: usize,
        /// The menu's left.
        x: f32,
        /// The app opened `open` itself.
        shown: bool,
        picked: Rc<RefCell<Vec<String>>>,
    }

    impl SideHost {
        fn new(registry: &SharedRegistry, names: usize, x: f32) -> Self {
            SideHost {
                registry: registry.clone(),
                open: vec![],
                names,
                x,
                shown: false,
                picked: Rc::default(),
            }
        }
    }

    impl Render for SideHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let mut scope = RegistryScope::root(&self.registry);
            let list = |of: &str| {
                let name = |n| {
                    let (title, picked) = (format!("{of}, name {n}"), self.picked.clone());
                    CascadeEntry::item(title.clone(), move |_, _| {
                        picked.borrow_mut().push(title.clone())
                    })
                };
                CascadeEntry::submenu(of, (0..self.names).map(name).collect())
            };
            let entries = vec![
                CascadeEntry::item("Top", |_, _| {}),
                list("One"),
                list("Two"),
                CascadeEntry::item("End", |_, _| {}),
            ];
            let me = cx.entity();
            let draw = if self.shown { cascade_shown } else { cascade };
            let menu = draw(
                "side-cascade",
                entries,
                &self.open,
                None,
                Rc::new(move |path, _, cx| {
                    me.update(cx, |h, cx| {
                        h.open = path;
                        h.shown = false;
                        cx.notify();
                    })
                }),
                Rc::new(|_, _| {}),
                &mut scope,
            );
            div()
                .size_full()
                .pl(px(self.x))
                .child(div().relative().w(px(80.)).h(px(20.)).children(menu))
        }
    }

    /// With room beside the menu a submenu opens under the pointer, with no
    /// heading. Without, it would cover the menu: it opens on a click only,
    /// says what it is, and says so also once it is scrolled.
    #[gpui::test]
    fn a_submenu_without_room_waits_for_a_click(cx: &mut TestAppContext) {
        for (width, names) in [(600., 3), (300., 3), (300., 40)] {
            let registry = SharedRegistry::default();
            let host = SideHost::new(&registry, names, 0.);
            let (_, cx) = cx.add_window_view(move |_, _| host);
            cx.simulate_resize(size(px(width), px(240.)));
            cx.run_until_parked();
            let room = width > 500.;
            let count = || items(&registry).len();
            let headings = || -> Vec<Element> {
                let all = registry.borrow();
                let texts = all.elements().iter().filter(|e| e.role == "text");
                texts.cloned().collect()
            };
            for label in ["One", "Two"] {
                let at = item(&registry, label).bounds.center();
                cx.simulate_mouse_move(at, None, Modifiers::none());
                cx.run_until_parked();
                assert_eq!(count(), if room { 4 + names } else { 4 }, "{label} {width}");
                assert!(headings().is_empty(), "{label} {width}");
            }
            let at = item(&registry, "One").bounds.center();
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
            assert_eq!(count(), 4 + names, "{width}");
            let first = item(&registry, "One, name 0");
            if room {
                assert!(headings().is_empty(), "{width}");
                continue;
            }
            let says = || {
                let all = headings();
                assert_eq!(all.len(), 1);
                assert_eq!(all[0].label, "One");
                all[0].bounds
            };
            let title = says();
            assert!(title.bottom() <= first.bounds.top(), "{title:?} {first:?}");
            assert!(title.top() >= px(0.) && title.right() <= px(width));
            let last = format!("One, name {}", names - 1);
            wheel_to(&registry, first.bounds.center(), &last, cx);
            assert_eq!(says(), title, "it stays");
            let last = item(&registry, &last).bounds;
            assert!(last.bottom() <= px(240.), "{last:?}");
        }
    }

    fn texts(registry: &SharedRegistry) -> Vec<String> {
        let all = registry.borrow();
        let texts = all.elements().iter().filter(|e| e.role == "text");
        texts.map(|e| e.label.clone()).collect()
    }

    /// The `count`th click of a multiple click at `at`.
    fn press(at: gpui::Point<Pixels>, count: usize, cx: &mut VisualTestContext) {
        cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
        });
        cx.run_until_parked();
    }

    /// With room at the menu's left only, a submenu opens there under the
    /// pointer, level with its row and with no heading.
    #[gpui::test]
    fn a_submenu_opens_to_the_left_where_only_that_has_room(cx: &mut TestAppContext) {
        let registry = SharedRegistry::default();
        let host = SideHost::new(&registry, 3, 300.);
        let (_, cx) = cx.add_window_view(move |_, _| host);
        cx.simulate_resize(size(px(400.), px(240.)));
        cx.run_until_parked();
        for label in ["One", "Two", "One"] {
            let row = item(&registry, label).bounds;
            cx.simulate_mouse_move(row.center(), None, Modifiers::none());
            cx.run_until_parked();
            assert_eq!(items(&registry).len(), 7, "{label}");
            assert!(texts(&registry).is_empty(), "{label}");
            let first = item(&registry, &format!("{label}, name 0")).bounds;
            assert!(first.left() >= px(0.), "{first:?}");
            let gap = row.left() - first.right();
            assert!(gap >= px(0.) && gap < px(6.), "{first:?} {row:?}");
            assert!((first.top() - row.top()).abs() < px(12.), "{first:?}");
        }
        let (row, first) = (item(&registry, "One"), item(&registry, "One, name 0"));
        // The pointer goes straight to it and it stays.
        let at = point(row.bounds.left() + px(1.), first.bounds.center().y);
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.simulate_mouse_move(first.bounds.center(), None, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(item(&registry, "One, name 0").bounds, first.bounds);
    }

    /// A path the app opened itself shows with no click, under its heading,
    /// until the pointer opens another.
    #[gpui::test]
    fn a_path_the_app_opened_shows_without_room(cx: &mut TestAppContext) {
        let registry = SharedRegistry::default();
        let mut host = SideHost::new(&registry, 1, 0.);
        (host.open, host.shown) = (vec![2], true);
        let (_, cx) = cx.add_window_view(move |_, _| host);
        cx.simulate_resize(size(px(200.), px(240.)));
        cx.run_until_parked();
        assert_eq!(items(&registry).len(), 5);
        assert_eq!(texts(&registry), ["Two"]);
        // One stands above Two's list.
        let one = item(&registry, "One").bounds.center();
        cx.simulate_mouse_move(one, None, Modifiers::none());
        cx.run_until_parked();
        assert!(texts(&registry).is_empty(), "One waits for its click");
        assert_eq!(items(&registry).len(), 4);
    }

    /// The second click of a double click on a submenu's row picks nothing
    /// in the list that the first opened under the pointer, and a click
    /// after it does.
    #[gpui::test]
    fn a_double_click_picks_nothing_in_the_list_it_opens(cx: &mut TestAppContext) {
        let registry = SharedRegistry::default();
        // So low that the list moves up, over its row.
        let host = SideHost::new(&registry, 8, 0.);
        let picked = host.picked.clone();
        let (_, cx) = cx.add_window_view(move |_, _| host);
        cx.simulate_resize(size(px(200.), px(240.)));
        cx.run_until_parked();
        let at = item(&registry, "Two").bounds.center();
        press(at, 1, cx);
        let under = items(&registry).into_iter().skip(4);
        let under = under.filter(|e| e.bounds.contains(&at)).count();
        assert_eq!(under, 1, "a name is under the pointer");
        press(at, 2, cx);
        press(at, 3, cx);
        assert!(picked.borrow().is_empty(), "{picked:?}");
        assert_eq!(items(&registry).len(), 12, "the list stays");
        press(at, 1, cx);
        assert_eq!(picked.borrow().len(), 1);
    }

    /// A menu whose "Poly" opens octaves, each of which opens notes.
    struct Deep {
        registry: SharedRegistry,
        open: Vec<usize>,
        x: f32,
    }

    impl Render for Deep {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let mut scope = RegistryScope::root(&self.registry);
            let leaf = |title: String| CascadeEntry::item(title, |_, _| {});
            let octave = |o| {
                let notes = (0..12).map(|n| leaf(format!("Note {o}.{n}")));
                CascadeEntry::submenu(format!("Octave {o}"), notes.collect())
            };
            let entries = vec![
                leaf("Top".into()),
                CascadeEntry::submenu("Poly", (0..8).map(octave).collect()),
                leaf("End".into()),
            ];
            let me = cx.entity();
            let menu = cascade(
                "deep-cascade",
                entries,
                &self.open,
                None,
                Rc::new(move |path, _, cx| {
                    me.update(cx, |h, cx| {
                        h.open = path;
                        cx.notify();
                    })
                }),
                Rc::new(|_, _| {}),
                &mut scope,
            );
            div()
                .size_full()
                .pl(px(self.x))
                .child(div().relative().w(px(80.)).h(px(20.)).children(menu))
        }
    }

    /// A third list goes on to the side of the second; it never turns back
    /// over the first menu, and with no other room waits for its click.
    #[gpui::test]
    fn a_third_list_covers_no_open_menu(cx: &mut TestAppContext) {
        // The menu's left, the window's width, and the sides of the second
        // and the third list (none: it has no room).
        for (x, width, second, third) in [
            (0., 900., "right", Some("right")),
            (900., 1152., "left", Some("left")),
            (700., 1152., "right", None),
            (200., 460., "left", None),
        ] {
            let registry = SharedRegistry::default();
            let host = Deep {
                registry: registry.clone(),
                open: vec![],
                x,
            };
            let (_, cx) = cx.add_window_view(move |_, _| host);
            cx.simulate_resize(size(px(width), px(500.)));
            cx.run_until_parked();
            let over = |label: &str, cx: &mut VisualTestContext| {
                let at = item(&registry, label).bounds.center();
                cx.simulate_mouse_move(at, None, Modifiers::none());
                cx.run_until_parked();
                at
            };
            let side = |from: &str, to: &str| {
                let (a, b) = (item(&registry, from).bounds, item(&registry, to).bounds);
                if b.left() >= a.right() {
                    "right"
                } else {
                    assert!(b.right() <= a.left(), "{b:?} beside {a:?}");
                    "left"
                }
            };
            over("Poly", cx);
            assert_eq!(side("Poly", "Octave 0"), second, "{x} {width}");
            let at = over("Octave 0", cx);
            let there = items(&registry).iter().any(|e| e.label == "Note 0.0");
            assert_eq!(there, third.is_some(), "{x} {width}");
            assert!(texts(&registry).is_empty());
            if let Some(third) = third {
                assert_eq!(side("Octave 0", "Note 0.0"), third, "{x} {width}");
                let (menu, notes) = (item(&registry, "Top"), item(&registry, "Note 0.0"));
                let apart = notes.bounds.right() <= menu.bounds.left()
                    || notes.bounds.left() >= menu.bounds.right();
                assert!(apart, "{notes:?} over {menu:?}");
                continue;
            }
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
            item(&registry, "Note 0.0");
            assert_eq!(texts(&registry), ["Octave 0"]);
        }
    }

    /// A window showing one cascading menu open along `open`.
    struct Host {
        registry: SharedRegistry,
        open: Vec<usize>,
        log: Rc<RefCell<Vec<String>>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut scope = RegistryScope::root(&self.registry);
            let (picked, opened, closed) = (self.log.clone(), self.log.clone(), self.log.clone());
            let leaf = CascadeEntry::item("Leaf", move |_, _| {
                picked.borrow_mut().push("pick".into());
            });
            let entries = vec![
                CascadeEntry::item("Top", |_, _| {}),
                CascadeEntry::Separator,
                CascadeEntry::submenu(
                    "One",
                    vec![CascadeEntry::submenu(
                        "Two",
                        vec![CascadeEntry::submenu("Three", vec![leaf])],
                    )],
                ),
            ];
            let menu = cascade(
                "test-cascade",
                entries,
                &self.open,
                None,
                Rc::new(move |path, _, _| opened.borrow_mut().push(format!("open {path:?}"))),
                Rc::new(move |_, _| closed.borrow_mut().push("close".into())),
                &mut scope,
            );
            div()
                .size_full()
                .child(div().relative().w(px(80.)).h(px(20.)).children(menu))
        }
    }

    #[gpui::test]
    fn a_nested_submenu_opens_along_its_path(cx: &mut TestAppContext) {
        let registry = SharedRegistry::default();
        let log = Rc::new(RefCell::new(Vec::new()));
        let (shared, logged) = (registry.clone(), log.clone());
        let (_, cx) = cx.add_window_view(move |_, _| Host {
            registry: shared,
            open: vec![2, 0, 0],
            log: logged,
        });
        cx.run_until_parked();
        let items: Vec<_> = registry
            .borrow()
            .elements()
            .iter()
            .filter(|e| e.role == "menuitem")
            .cloned()
            .collect();
        let labels: Vec<&str> = items.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Top", "One", "Two", "Three", "Leaf"]);
        let at = items[4].bounds.center();
        cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 1,
        });
        cx.run_until_parked();
        let log = log.borrow();
        let picked: Vec<&str> = log
            .iter()
            .map(String::as_str)
            .filter(|l| !l.starts_with("open"))
            .collect();
        assert_eq!(picked, ["pick", "close"]);
    }

    #[gpui::test]
    fn a_closed_submenu_shows_only_its_row(cx: &mut TestAppContext) {
        let registry = SharedRegistry::default();
        let shared = registry.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Host {
            registry: shared,
            open: vec![],
            log: Rc::default(),
        });
        cx.run_until_parked();
        let labels: Vec<String> = registry
            .borrow()
            .elements()
            .iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| e.label.clone())
            .collect();
        assert_eq!(labels, ["Top", "One"]);
    }
    /// Forty made-up ports, short and long names mixed.
    fn ports() -> Vec<String> {
        (1..=40)
            .map(|n| match n % 3 {
                0 => format!("Keys {n}"),
                1 => format!("Rack Interface 8x8 Port {n}"),
                _ => format!("Stage Interface With A Long Name Bank {n} MIDI IN"),
            })
            .collect()
    }

    /// The row of the long submenu, and of the short one, in [`LongHost`].
    const LONG: usize = 45;
    const SHORT: usize = 50;

    /// Sixty rows; "Ports" opens the forty ports, "Short" one item.
    struct LongHost {
        registry: SharedRegistry,
        open: Vec<usize>,
        picked: Rc<RefCell<Vec<String>>>,
    }

    impl Render for LongHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let mut scope = RegistryScope::root(&self.registry);
            let entries = (0..60)
                .map(|n| match n {
                    LONG => CascadeEntry::submenu(
                        "Ports",
                        ports()
                            .into_iter()
                            .enumerate()
                            .map(|(i, p)| {
                                let (picked, title) = (self.picked.clone(), p.clone());
                                CascadeEntry::Item {
                                    title: p,
                                    checked: i == 33,
                                    enabled: true,
                                    icon: None,
                                    pick: Rc::new(move |_, _| {
                                        picked.borrow_mut().push(title.clone())
                                    }),
                                }
                            })
                            .collect(),
                    ),
                    SHORT => {
                        CascadeEntry::submenu("Short", vec![CascadeEntry::item("Leaf", |_, _| {})])
                    }
                    _ => CascadeEntry::item(format!("Row {n}"), |_, _| {}),
                })
                .collect();
            let me = cx.entity();
            let menu = cascade(
                "long-cascade",
                entries,
                &self.open,
                None,
                Rc::new(move |path, _, cx| {
                    me.update(cx, |h, cx| {
                        h.open = path;
                        cx.notify();
                    })
                }),
                Rc::new(|_, _| {}),
                &mut scope,
            );
            div()
                .size_full()
                .child(div().relative().w(px(80.)).h(px(20.)).children(menu))
        }
    }

    fn items(registry: &SharedRegistry) -> Vec<Element> {
        registry
            .borrow()
            .elements()
            .iter()
            .filter(|e| e.role == "menuitem")
            .cloned()
            .collect()
    }

    fn item(registry: &SharedRegistry, label: &str) -> Element {
        items(registry)
            .into_iter()
            .find(|e| e.label == label)
            .unwrap_or_else(|| panic!("no {label}"))
    }

    fn shown(registry: &SharedRegistry, e: &Element) -> Option<Bounds<Pixels>> {
        registry.borrow().visible_part(e)
    }

    /// Scrolls the list `over` is in until `label` is wholly in view.
    fn wheel_to(
        registry: &SharedRegistry,
        over: gpui::Point<Pixels>,
        label: &str,
        cx: &mut VisualTestContext,
    ) {
        for _ in 0..200 {
            let e = item(registry, label);
            if shown(registry, &e) == Some(e.bounds) {
                return;
            }
            cx.simulate_event(ScrollEvent {
                position: over,
                delta: ScrollDelta::Pixels(point(px(0.), px(-20.))),
                ..Default::default()
            });
            cx.run_until_parked();
        }
        panic!("{label} never came into view");
    }

    /// Owner report 2026-12-02: a menu longer than its window scrolls, at
    /// each level; a submenu opens beside its row after the scrolling, the
    /// wheel moves only the list it is over, and every item stays listed.
    #[gpui::test]
    fn a_long_cascade_scrolls_at_each_level(cx: &mut TestAppContext) {
        for window in [size(px(1152.), px(720.)), size(px(480.), px(320.))] {
            let registry = SharedRegistry::default();
            let picked = Rc::new(RefCell::new(vec![]));
            let (shared, log) = (registry.clone(), picked.clone());
            let (_, cx) = cx.add_window_view(move |_, _| LongHost {
                registry: shared,
                open: vec![],
                picked: log,
            });
            cx.simulate_resize(window);
            cx.run_until_parked();
            let inside = Bounds::new(point(px(0.), px(0.)), window);
            let fits = |least: usize| {
                let parts: Vec<_> = items(&registry)
                    .iter()
                    .filter_map(|e| shown(&registry, e))
                    .collect();
                assert!(parts.len() >= least, "{} rows show", parts.len());
                for b in parts {
                    assert!(b.is_contained_within(&inside), "{b:?} in {window:?}");
                }
            };
            fits(8);
            assert_eq!(items(&registry).len(), 60);
            let over = item(&registry, "Row 2").bounds.center();
            wheel_to(&registry, over, "Short", cx);
            assert!(shown(&registry, &item(&registry, "Row 2")).is_none());
            // The short submenu: at its row's right, level with it.
            let row = item(&registry, "Short").bounds;
            cx.simulate_mouse_move(row.center(), None, Modifiers::none());
            cx.run_until_parked();
            let leaf = item(&registry, "Leaf").bounds;
            assert!(
                (leaf.top() - row.top()).abs() < px(12.),
                "{leaf:?} beside {row:?}"
            );
            assert!(leaf.left() >= row.right() - px(2.), "{leaf:?} {row:?}");
            // The long one: whole in the tree, open at its checked item.
            wheel_to(&registry, row.center(), "Ports", cx);
            let row = item(&registry, "Ports").bounds;
            cx.simulate_mouse_move(row.center(), None, Modifiers::none());
            // In the small window there is no room for it beside the menu.
            cx.simulate_click(row.center(), Modifiers::none());
            cx.run_until_parked();
            let all = ports();
            let listed: Vec<String> = items(&registry)
                .into_iter()
                .map(|e| e.label)
                .filter(|l| all.contains(l))
                .collect();
            assert_eq!(listed, all);
            fits(16);
            let checked = item(&registry, &all[33]);
            assert_eq!(shown(&registry, &checked), Some(checked.bounds));
            // The wheel over it moves it alone.
            let over = checked.bounds.center();
            wheel_to(&registry, over, &all[39], cx);
            assert_eq!(item(&registry, "Ports").bounds, row);
            let last = item(&registry, &all[39]).bounds;
            cx.simulate_click(last.center(), Modifiers::none());
            cx.run_until_parked();
            assert_eq!(picked.take(), [all[39].clone()]);
        }
    }
}
