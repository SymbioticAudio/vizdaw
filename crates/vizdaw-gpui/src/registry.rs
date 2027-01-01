//! The elements a window exposes to the control channel's `ui.tree` and
//! `ui.click` (GPUI has no accessibility tree yet). Every clickable control
//! records its role, label and bounds while drawing. IDs follow the control
//! channel's rule (`core_control::element`); the path part comes from the
//! view tree: each container pushes a [`RegistryScope`] while rendering, so
//! a control's path is its place among its container's children, and a
//! moved or reordered container changes it (the old ID then answers
//! `no_element` instead of clicking something else).

use std::cell::RefCell;
use std::rc::Rc;

use core_control::{ControlError, ErrorCode};
use gpui::{Bounds, Hsla, IntoElement, Pixels, ScrollHandle, Styled, canvas, point};
use serde_json::{Value, json};
use vizdaw_app::app_icon::AppIcon;

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub id: String,
    pub path: Vec<u32>,
    pub role: String,
    pub label: String,
    pub bounds: Bounds<Pixels>,
    pub enabled: bool,
    /// The text a readout or field shows (a toggle: "on" or "off").
    pub value: Option<String>,
    /// A field that has the keyboard.
    pub focused: bool,
    /// Selected (a block, a segment of a picker): `ui.tree` says so.
    pub selected: bool,
}

/// An icon as drawn (`icons::icon`). It is no element: it has no path and
/// no ID.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnIcon {
    pub icon: AppIcon,
    pub bounds: Bounds<Pixels>,
    pub color: Hsla,
}

/// What one window drew last frame.
#[derive(Debug, Default, Clone)]
pub struct Registry {
    elements: Vec<Element>,
    icons: Vec<DrawnIcon>,
    /// Scrolling containers: a container's path and the bounds it clips
    /// its children to.
    clips: Vec<(Vec<u32>, Bounds<Pixels>)>,
    /// The pop-up lists (`popup_list`).
    popups: Vec<PopupArea>,
    /// What a control does, by its path: the registered command it runs,
    /// or that it opens a menu (mixer channel menu slice, design point 6).
    does: Vec<(Vec<u32>, Does)>,
}

/// What a control does when pressed, as its draw records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// Runs this registered command.
    Command(&'static str),
    /// Opens a menu or submenu (no action of its own).
    Opens,
}

/// A pop-up list: what it shows its rows in, and how it scrolls them.
#[derive(Debug, Clone)]
struct PopupArea {
    /// Its rows' paths.
    rows: Vec<Vec<u32>>,
    view: Bounds<Pixels>,
    scroll: ScrollHandle,
}

/// A window's registry, shared with the draw callbacks that fill it.
pub type SharedRegistry = Rc<RefCell<Registry>>;

impl Registry {
    pub fn clear(&mut self) {
        self.elements.clear();
        self.icons.clear();
        self.clips.clear();
        self.popups.clear();
        self.does.clear();
    }

    /// What the control at `path` does, when its draw said.
    pub fn does(&self, path: &[u32]) -> Option<Does> {
        self.does.iter().find(|(p, _)| p == path).map(|(_, d)| *d)
    }

    /// Records a pop-up list showing in `view` the elements recorded from
    /// index `from` on, scrolled by `scroll`. `in_order`: they move to
    /// where their container is in the tree (they were drawn after the
    /// whole list around the row they hang from).
    pub(crate) fn record_popup(
        &mut self,
        from: usize,
        view: Bounds<Pixels>,
        scroll: &ScrollHandle,
        in_order: bool,
    ) {
        let rows: Vec<Vec<u32>> = self.elements[from..]
            .iter()
            .map(|e| e.path.clone())
            .collect();
        if in_order
            && let Some(first) = rows.first()
            && let Some((_, list)) = first.split_last()
            && let Some((_, around)) = list.split_last()
            && let Some(to) = self.elements[..from]
                .iter()
                .position(|e| e.path.starts_with(around) && e.path.as_slice() > list)
        {
            self.elements[to..].rotate_right(rows.len());
        }
        self.popups.push(PopupArea {
            rows,
            view,
            scroll: scroll.clone(),
        });
    }

    /// The pop-up list `e` is a row of.
    fn popup_of(&self, e: &Element) -> Option<&PopupArea> {
        self.popups.iter().find(|p| p.rows.contains(&e.path))
    }

    /// Scrolls the pop-up list element `id` is in so that it shows; true
    /// when it had to (draw the window again to see it there).
    pub(crate) fn scroll_into_view(&self, id: &str) -> Result<bool, ControlError> {
        let e = self.resolve(id)?;
        let Some(p) = self.popup_of(e) else {
            return Ok(false);
        };
        let by = if e.bounds.top() < p.view.top() {
            p.view.top() - e.bounds.top()
        } else if e.bounds.bottom() > p.view.bottom() {
            p.view.bottom() - e.bounds.bottom()
        } else {
            return Ok(false);
        };
        p.scroll
            .set_offset(p.scroll.offset() + point(Pixels::ZERO, by));
        Ok(true)
    }

    /// Records that the container at `path` shows its children only
    /// inside `bounds` (it scrolls them).
    pub fn record_clip(&mut self, path: &[u32], bounds: Bounds<Pixels>) {
        self.clips.push((path.to_vec(), bounds));
    }

    /// The part of `e` that shows: its bounds cut to every scrolling
    /// container it is in; `None` when nothing of it shows (a click would
    /// land on whatever is drawn there). Menu items are drawn deferred,
    /// above every container: only the pop-up list they are in cuts them.
    pub fn visible_part(&self, e: &Element) -> Option<Bounds<Pixels>> {
        if let Some(p) = self.popup_of(e) {
            let shown = e.bounds.intersect(&p.view);
            return (e.bounds.intersects(&p.view)
                && shown.size.width > Pixels::ZERO
                && shown.size.height > Pixels::ZERO)
                .then_some(shown);
        }
        if e.role == "menuitem" {
            return Some(e.bounds);
        }
        let mut shown = e.bounds;
        for (path, clip) in &self.clips {
            if e.path.len() > path.len() && e.path.starts_with(path) {
                if !shown.intersects(clip) {
                    return None;
                }
                shown = shown.intersect(clip);
            }
        }
        (shown.size.width > Pixels::ZERO && shown.size.height > Pixels::ZERO).then_some(shown)
    }

    pub fn record(
        &mut self,
        path: &[u32],
        role: &str,
        label: &str,
        bounds: Bounds<Pixels>,
        enabled: bool,
    ) {
        self.record_with(path, role, label, bounds, enabled, None, false, false);
    }

    /// As [`record`](Self::record), with the node's `value`, `focused` and
    /// `selected`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_with(
        &mut self,
        path: &[u32],
        role: &str,
        label: &str,
        bounds: Bounds<Pixels>,
        enabled: bool,
        value: Option<&str>,
        focused: bool,
        selected: bool,
    ) {
        self.elements.push(Element {
            id: core_control::element::element_id(path, role, label),
            path: path.to_vec(),
            role: role.to_owned(),
            label: label.to_owned(),
            bounds,
            enabled,
            value: value.map(str::to_owned),
            focused,
            selected,
        });
    }

    pub fn elements(&self) -> &[Element] {
        &self.elements
    }

    /// The first control drawn that runs `id` (its `does` is
    /// `Command(id)`) and shows (Show \u{203a}, Help slice Task 9).
    pub fn doing(&self, id: &str) -> Option<&Element> {
        self.elements.iter().find(|e| {
            matches!(self.does(&e.path), Some(Does::Command(c)) if c == id)
                && self.visible_part(e).is_some()
        })
    }

    pub(crate) fn record_icon(&mut self, icon: DrawnIcon) {
        self.icons.push(icon);
    }

    /// The icons, in the order they were painted.
    pub fn icons(&self) -> &[DrawnIcon] {
        &self.icons
    }

    /// The `ui.tree` reply body (flat: every node is a child of the
    /// window), and beside the nodes the icons drawn, by role.
    pub fn tree(&self) -> Value {
        let nodes: Vec<Value> = self
            .elements
            .iter()
            .map(|e| {
                let mut n = json!({
                    "id": e.id,
                    "role": e.role,
                    "label": e.label,
                    "frame": frame(e.bounds),
                    "enabled": e.enabled,
                });
                if e.role == "button" {
                    n["actions"] = json!(["press"]);
                }
                if let Some(v) = &e.value {
                    n["value"] = json!(v);
                }
                if e.focused {
                    n["focused"] = json!(true);
                }
                if e.selected {
                    n["selected"] = json!(true);
                }
                n
            })
            .collect();
        let icons: Vec<Value> = self
            .icons
            .iter()
            .map(|i| json!({ "icon": i.icon.role(), "frame": frame(i.bounds) }))
            .collect();
        json!({ "truncated": false, "nodes": nodes, "icons": icons })
    }

    /// The element `id` names, if one with the same path, role and label
    /// is still drawn.
    pub fn resolve(&self, id: &str) -> Result<&Element, ControlError> {
        let r = core_control::element::parse(id)
            .map_err(|m| ControlError::new(ErrorCode::InvalidParams, m))?;
        self.elements
            .iter()
            .find(|e| {
                e.path == r.path && core_control::element::check(&e.role, &e.label) == r.check
            })
            .ok_or_else(|| ControlError::new(ErrorCode::NoElement, format!("no element {id}")))
    }
}

/// `bounds` as the tree writes it.
fn frame(bounds: Bounds<Pixels>) -> Value {
    json!({
        "x": f32::from(bounds.origin.x),
        "y": f32::from(bounds.origin.y),
        "width": f32::from(bounds.size.width),
        "height": f32::from(bounds.size.height),
    })
}

/// One container's place in the view tree while it renders. Children take
/// the next index in render order: [`container`](Self::container) for a
/// nested container, [`control`](Self::control) for a recorded control.
#[derive(Clone)]
pub struct RegistryScope {
    registry: SharedRegistry,
    path: Vec<u32>,
    next: u32,
}

impl RegistryScope {
    /// The window's root scope; clears what the last frame recorded.
    pub fn root(registry: &SharedRegistry) -> Self {
        registry.borrow_mut().clear();
        RegistryScope {
            registry: registry.clone(),
            path: Vec::new(),
            next: 0,
        }
    }

    /// The window's registry.
    pub fn registry(&self) -> SharedRegistry {
        self.registry.clone()
    }

    /// The path of this container.
    pub fn path(&self) -> &[u32] {
        &self.path
    }

    fn take_index(&mut self) -> Vec<u32> {
        let mut path = self.path.clone();
        path.push(self.next);
        self.next += 1;
        path
    }

    /// The scope of the next child container.
    pub fn container(&mut self) -> RegistryScope {
        RegistryScope {
            registry: self.registry.clone(),
            path: self.take_index(),
            next: 0,
        }
    }

    /// An invisible overlay that records this container itself (a
    /// `group`, say) with its bounds; its controls are its children in
    /// `ui.tree` paths. Add it as a child of the container, which must be
    /// `.relative()`. It takes no index.
    pub fn this(&self, role: &str, label: &str, enabled: bool) -> impl IntoElement {
        overlay(
            self.registry.clone(),
            self.path.clone(),
            Node::new(role, label, enabled),
        )
    }

    /// As [`this`](Self::this), `selected` or not (a table's row).
    pub fn this_selected(
        &self,
        role: &str,
        label: &str,
        enabled: bool,
        selected: bool,
    ) -> impl IntoElement {
        let mut node = Node::new(role, label, enabled);
        node.selected = selected;
        overlay(self.registry.clone(), self.path.clone(), node)
    }

    /// An invisible overlay that records this container as a scrolling
    /// one: its children show only inside its bounds. Add it as a child of
    /// the clipping (`overflow_hidden`, `.relative()`) element. It takes no
    /// index.
    pub fn clip(&self) -> impl IntoElement + use<> {
        let registry = self.registry.clone();
        let path = self.path.clone();
        canvas(
            move |bounds, _, _| registry.borrow_mut().record_clip(&path, bounds),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// An invisible overlay that records the next child control with its
    /// parent's bounds when drawn. Add it as a child of the control, which
    /// must be `.relative()`. It is pinned to the parent's corner: an
    /// absolute child without insets sits where it would flow (after the
    /// text in a block container).
    pub fn control(&mut self, role: &str, label: &str, enabled: bool) -> impl IntoElement {
        let path = self.take_index();
        overlay(self.registry.clone(), path, Node::new(role, label, enabled))
    }

    /// As [`control`](Self::control), with the text the control shows as
    /// the node's `value` (when `Some`) and `focused` (when true).
    pub fn control_with(
        &mut self,
        role: &str,
        label: &str,
        enabled: bool,
        value: Option<&str>,
        focused: bool,
    ) -> impl IntoElement {
        let path = self.take_index();
        let mut node = Node::new(role, label, enabled);
        node.value = value.map(str::to_owned);
        node.focused = focused;
        overlay(self.registry.clone(), path, node)
    }

    /// As [`control_selected`](Self::control_selected), saying what the
    /// control does ([`Registry::does`]) when `does` is given.
    pub fn control_doing(
        &mut self,
        role: &str,
        label: &str,
        enabled: bool,
        selected: bool,
        does: Option<Does>,
    ) -> impl IntoElement {
        let path = self.take_index();
        if let Some(d) = does {
            self.registry.borrow_mut().does.push((path.clone(), d));
        }
        let mut node = Node::new(role, label, enabled);
        node.selected = selected;
        overlay(self.registry.clone(), path, node)
    }

    /// As [`control_doing`](Self::control_doing) for an element that knows
    /// its bounds: they are recorded without an overlay.
    pub(crate) fn recording(
        &mut self,
        role: &'static str,
        label: String,
        enabled: bool,
        selected: bool,
        does: Does,
    ) -> impl FnOnce(Bounds<Pixels>) + use<> {
        let (path, registry) = (self.take_index(), self.registry.clone());
        registry.borrow_mut().does.push((path.clone(), does));
        move |bounds| {
            let mut all = registry.borrow_mut();
            all.record_with(&path, role, &label, bounds, enabled, None, false, selected);
        }
    }

    /// As [`control_with`](Self::control_with), saying what the control
    /// does ([`Registry::does`]): a pop-up's face that shows its value and
    /// opens its menu.
    pub fn control_valued_doing(
        &mut self,
        role: &str,
        label: &str,
        enabled: bool,
        value: Option<&str>,
        does: Does,
    ) -> impl IntoElement {
        let path = self.take_index();
        self.registry.borrow_mut().does.push((path.clone(), does));
        let mut node = Node::new(role, label, enabled);
        node.value = value.map(str::to_owned);
        overlay(self.registry.clone(), path, node)
    }

    /// As [`control`](Self::control), with the node's `value` (when
    /// `Some`) and `selected` (a picker's segment, a menu's current item).
    pub fn control_selected(
        &mut self,
        role: &str,
        label: &str,
        enabled: bool,
        value: Option<&str>,
        selected: bool,
    ) -> impl IntoElement {
        let path = self.take_index();
        let mut node = Node::new(role, label, enabled);
        node.value = value.map(str::to_owned);
        node.selected = selected;
        overlay(self.registry.clone(), path, node)
    }
}

/// Records a container's children with bounds known only while drawing
/// (an editor canvas's items), from the container's next index on. Take
/// it when the container has no other recorded children.
pub struct ChildRecorder {
    registry: SharedRegistry,
    path: Vec<u32>,
    next: u32,
}

impl ChildRecorder {
    /// Records the next child, a control with `bounds` in window space,
    /// `selected` or not.
    pub fn record(
        &mut self,
        role: &str,
        label: &str,
        bounds: Bounds<Pixels>,
        enabled: bool,
        selected: bool,
    ) {
        let mut path = self.path.clone();
        path.push(self.next);
        self.next += 1;
        self.registry
            .borrow_mut()
            .record_with(&path, role, label, bounds, enabled, None, false, selected);
    }

    /// As [`record`](Self::record), with the node's `value`.
    pub fn record_value(
        &mut self,
        role: &str,
        label: &str,
        bounds: Bounds<Pixels>,
        selected: bool,
        value: &str,
    ) {
        let mut path = self.path.clone();
        path.push(self.next);
        self.next += 1;
        self.registry.borrow_mut().record_with(
            &path,
            role,
            label,
            bounds,
            true,
            Some(value),
            false,
            selected,
        );
    }
}

impl RegistryScope {
    /// A recorder of this container's children, for a draw callback.
    pub fn children(&mut self) -> ChildRecorder {
        ChildRecorder {
            registry: self.registry.clone(),
            path: self.path.clone(),
            next: self.next,
        }
    }
}

/// What an overlay records.
struct Node {
    role: String,
    label: String,
    enabled: bool,
    value: Option<String>,
    focused: bool,
    selected: bool,
}

impl Node {
    fn new(role: &str, label: &str, enabled: bool) -> Self {
        Node {
            role: role.to_owned(),
            label: label.to_owned(),
            enabled,
            value: None,
            focused: false,
            selected: false,
        }
    }
}

fn overlay(registry: SharedRegistry, path: Vec<u32>, n: Node) -> impl IntoElement + use<> {
    canvas(
        move |bounds, _, _| {
            registry.borrow_mut().record_with(
                &path,
                &n.role,
                &n.label,
                bounds,
                n.enabled,
                n.value.as_deref(),
                n.focused,
                n.selected,
            )
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, ScrollHandle, point, px, size};

    use super::Registry;

    /// A submenu drawn after the whole list around its row follows its row
    /// in the tree, and its rows still belong to its own scrolling.
    #[test]
    fn a_submenu_drawn_late_follows_its_row() {
        let at = |y: f32| Bounds::new(point(px(0.), px(y)), size(px(10.), px(10.)));
        let mut r = Registry::default();
        let row = |r: &mut Registry, path: &[u32], label: &str, y: f32| {
            r.record(path, "menuitem", label, at(y), true)
        };
        row(&mut r, &[4, 0], "Open", 0.);
        row(&mut r, &[4, 1], "Recent", 10.);
        row(&mut r, &[4, 3], "Save", 20.);
        r.record(&[5], "button", "Play", at(90.), true);
        let (around, own) = (ScrollHandle::new(), ScrollHandle::new());
        r.record_popup(0, at(0.), &around, false);
        let from = r.elements().len();
        row(&mut r, &[4, 2, 0], "A", 10.);
        row(&mut r, &[4, 2, 1], "B", 20.);
        r.record_popup(from, at(10.), &own, true);
        let labels: Vec<&str> = r.elements().iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Open", "Recent", "A", "B", "Save", "Play"]);
        let b = r.elements()[3].clone();
        assert_eq!(r.visible_part(&b), None);
        assert!(r.scroll_into_view(&b.id).unwrap());
        assert_eq!(own.offset().y, px(-10.));
        assert_eq!(around.offset().y, px(0.));
        let a = r.elements()[2].id.clone();
        assert!(!r.scroll_into_view(&a).unwrap(), "in view");
    }
}
