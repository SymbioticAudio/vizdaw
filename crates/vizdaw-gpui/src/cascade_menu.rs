//! A menu with nested submenus (Swift's `NSMenu` with submenu items, as
//! the Strip Chart's row menu and the Modify panel's target pickers use):
//! a backdrop that closes it, and its list under its face (or at the
//! pointer). A submenu row shows a ▸ and opens its list beside it when
//! hovered or clicked; submenus nest to any depth. The rows are
//! `menuitem` in the tree. It looks like the mixer's menus
//! (`mixer_view.rs`'s `menu_rows`).
//!
//! Show › (Help slice Task 9) draws a copy of an app menu with it: its
//! rows are [`CascadeEntry::Command`], drawn as the menu bar draws its
//! rows (title, keys, the highlighted one filled), under a
//! [`CascadeEntry::Heading`] naming the item's path.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, px, rgb,
};

use vizdaw_app::app_icon::AppIcon;

use crate::popup_list::{PopupList, popup_anchor};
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

/// One line of a cascading menu.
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
    /// ([`LISTED_WIDTH`]) is cut with an ellipsis. In a list where a row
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
    /// A line that names the menu and does nothing (recorded as `text`).
    Heading(String),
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
struct Handlers {
    on_open: OnOpen,
    on_close: Pick,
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
    placed(id, entries, open, at, false, on_open, on_close, scope)
}

/// [`cascade`] for a face at the foot of a pane: the list opens above its
/// face (so the pointer is not over a row when it opens).
pub(crate) fn cascade_above(
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    on_open: OnOpen,
    on_close: Pick,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    placed(id, entries, open, None, true, on_open, on_close, scope)
}

#[allow(clippy::too_many_arguments)]
fn placed(
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    at: Option<Point<Pixels>>,
    above: bool,
    on_open: OnOpen,
    on_close: Pick,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    let closing = on_close.clone();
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
    let handlers = Handlers { on_open, on_close };
    let list = rows(id, entries, open, &[], &handlers, scope);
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
            CascadeEntry::Listed {
                title,
                checked,
                enabled,
                command,
                pick,
            } => {
                let on = checked == Some(true);
                let mut el = row_div(row, enabled)
                    .when(ticks, |d| {
                        let mark = on.then(|| "\u{2713}".into_any_element());
                        d.child(crate::icons::check_slot(mark))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title.clone()),
                    )
                    .child(scope.control_doing(
                        "menuitem",
                        &title,
                        enabled,
                        on,
                        Some(Does::Command(command)),
                    ));
                if enabled {
                    let close = handlers.on_close.clone();
                    el = el.on_click(move |_, window, cx| {
                        pick(window, cx);
                        close(window, cx);
                    });
                }
                list = list.row(el, on);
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
                    let close = handlers.on_close.clone();
                    el = el.on_click(move |_, window, cx| {
                        pick(window, cx);
                        close(window, cx);
                    });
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
                    let close = handlers.on_close.clone();
                    el = el.on_click(move |_, window, cx| {
                        pick(window, cx);
                        close(window, cx);
                    });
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
                if enabled {
                    let (clicked, hovered) = (handlers.on_open.clone(), handlers.on_open.clone());
                    let (a, b) = (path.clone(), path.clone());
                    el = el
                        // The press is the row's, not the backdrop's.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| clicked(a.clone(), window, cx))
                        .on_hover(move |over, window, cx| {
                            if *over {
                                hovered(b.clone(), window, cx);
                            }
                        });
                } else if let Some(help) = help {
                    el = crate::sheet_host::with_help(el, help);
                }
                if is_open {
                    let nested = rows(id, items, &open[1..], &path, handlers, scope);
                    el = el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_full()
                            .child(deferred(popup_anchor().child(nested)).with_priority(3)),
                    );
                }
                list = list.child(el);
            }
        }
    }
    list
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

    use super::{CascadeEntry, cascade};
    use crate::registry::{Element, RegistryScope, SharedRegistry};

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
