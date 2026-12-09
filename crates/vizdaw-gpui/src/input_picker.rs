//! A track's input picker (Swift `LaneHeaderView.inputMenu`,
//! `StripInputView`): an anchored menu of the model's sections (the
//! untitled "No Input", then "Audio", "MIDI Input", "MIDI Channel" as the
//! track records), a separator between sections and a ✓ on the track's
//! input, then, for a MIDI input, the "MPE Input" sections (Swift
//! `addMpe`, `E/LaneHeaderView.swift:566-584`). The track header and the
//! mixer strip share it; each owns its open state. A backdrop under the
//! list closes it on a click outside, so one picker is open per window;
//! Escape and a choice close it too.
//!
//! The header's output and destination pickers draw through the same
//! popup ([`items_popup`]) with their own row type.
//!
//! In the tree: each section title (and a disabled item) is a disabled
//! `menuitem`, each choice a `menuitem` (selected: the checked one).

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, anchored, deferred, div, point, px, rgb,
};
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::lane_inputs::{InputChoice, InputGroup};
use vizdaw_app::track_routing::mpe::{MpeChoice, MpeSection};
use vizdaw_ffi::edit::LaneInputRow;

use crate::arrangement::{menu_list, menu_separator};
use crate::icons::{SMALL, icon};
use crate::popup_list::popup_anchor;
use crate::registry::RegistryScope;
use crate::transport_bar::colors;

/// One row of the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerRow {
    /// A section's title (not chosen).
    Title(String),
    /// Shown, not chosen: why a section lists no ports.
    Note(String),
    Separator,
    Choice {
        choice: InputChoice,
        /// The track's input now.
        checked: bool,
    },
    /// An MPE Input choice (checked as the setting was when built; it
    /// applies over the setting at the pick).
    Mpe {
        choice: MpeChoice,
    },
}

/// The picker's rows for the `(groups, mpe_sections)` pair
/// (`LaneInputs::input_menu`) with `current` checked (Swift: a separator
/// before every section but the first, a disabled title for a titled
/// one; each MPE section after a separator and its title, `addMpe`).
pub fn rows(
    (groups, mpe): (Vec<InputGroup>, Vec<MpeSection>),
    current: Option<&LaneInputRow>,
) -> Vec<PickerRow> {
    let mut out = vec![];
    for (i, g) in groups.into_iter().enumerate() {
        if i > 0 {
            out.push(PickerRow::Separator);
        }
        if !g.title.is_empty() {
            out.push(PickerRow::Title(g.title.into()));
        }
        for c in g.choices {
            let checked = c.input.as_ref() == current;
            out.push(PickerRow::Choice { choice: c, checked });
        }
        if let Some(note) = g.note {
            out.push(PickerRow::Note(note));
        }
    }
    for section in mpe {
        out.push(PickerRow::Separator);
        out.push(PickerRow::Title(section.title));
        out.extend(
            section
                .choices
                .into_iter()
                .map(|choice| PickerRow::Mpe { choice }),
        );
    }
    out
}

/// What a picker's choice is.
#[derive(Debug, Clone, PartialEq)]
pub enum Picked {
    Input(InputChoice),
    Mpe(MpeChoice),
}

/// What a choice does (the picker has closed).
pub type Choose = Rc<dyn Fn(Picked, &mut Window, &mut App)>;
/// What closes the picker.
pub type Close = Rc<dyn Fn(&mut Window, &mut App)>;

/// A row as the popup draws it, whatever the picker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    Title(String),
    Separator,
    /// Shown, not chosen (a list that could not be read).
    Disabled(String),
    Choice {
        title: String,
        checked: bool,
    },
}

/// What a popup's choice does: its row's index (the popup has closed).
pub(crate) type ChooseAt = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The input picker's popup: [`items_popup`] over [`PickerRow`]s.
pub fn popup(
    id: &'static str,
    rows: Vec<PickerRow>,
    scope: &mut RegistryScope,
    window: &Window,
    close: Close,
    choose: Choose,
) -> Vec<AnyElement> {
    let items = rows
        .iter()
        .map(|r| match r {
            PickerRow::Title(t) => Item::Title(t.clone()),
            PickerRow::Note(t) => Item::Disabled(t.clone()),
            PickerRow::Separator => Item::Separator,
            PickerRow::Choice { choice, checked } => Item::Choice {
                title: choice.title.clone(),
                checked: *checked,
            },
            PickerRow::Mpe { choice } => Item::Choice {
                title: choice.title.clone(),
                checked: choice.checked,
            },
        })
        .collect();
    let rows = Rc::new(rows);
    let at: ChooseAt = Rc::new(move |n, window, cx| match rows.get(n) {
        Some(PickerRow::Choice { choice, .. }) => choose(Picked::Input(choice.clone()), window, cx),
        Some(PickerRow::Mpe { choice }) => choose(Picked::Mpe(choice.clone()), window, cx),
        _ => {}
    });
    items_popup(id, items, scope, window, close, at)
}

/// The open picker: the backdrop over the window (a press on it closes
/// the picker) and the list anchored under its owner, which must be
/// `.relative()`. `id` names the list.
pub(crate) fn items_popup(
    id: &'static str,
    items: Vec<Item>,
    scope: &mut RegistryScope,
    window: &Window,
    close: Close,
    choose: ChooseAt,
) -> Vec<AnyElement> {
    let size = window.viewport_size();
    let closing = close.clone();
    let backdrop = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("input-picker-backdrop")
                .w(size.width)
                .h(size.height)
                .occlude()
                .on_any_mouse_down(move |_, window, cx| closing(window, cx)),
        ),
    )
    .with_priority(1)
    .into_any_element();
    let list = list(id, items, &mut scope.container(), close, choose);
    let list = div()
        .absolute()
        .top_full()
        .left_0()
        .child(deferred(popup_anchor().child(list)).with_priority(2))
        .into_any_element();
    vec![backdrop, list]
}

fn list(
    id: &'static str,
    items: Vec<Item>,
    scope: &mut RegistryScope,
    close: Close,
    choose: ChooseAt,
) -> AnyElement {
    let mut list = menu_list(id, scope).min_w(px(180.));
    for (n, item) in items.into_iter().enumerate() {
        let current = matches!(&item, Item::Choice { checked: true, .. });
        let row = match item {
            Item::Separator => menu_separator(),
            Item::Title(title) => div()
                .id(("input-picker-title", n))
                .relative()
                .px_3()
                .pt_1()
                .text_xs()
                .text_color(rgb(colors::dim()))
                .child(title.clone())
                .child(scope.control("menuitem", &title, false))
                .into_any_element(),
            Item::Disabled(title) => div()
                .id(("input-picker-disabled", n))
                .relative()
                .px_3()
                .py_1()
                .text_xs()
                .whitespace_nowrap()
                .text_color(rgb(colors::dim()))
                .child(title.clone())
                .child(scope.control("menuitem", &title, false))
                .into_any_element(),
            Item::Choice { title, checked } => {
                let (close, choose) = (close.clone(), choose.clone());
                div()
                    .id(("input-picker-item", n))
                    .relative()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .px_3()
                    .py_1()
                    .text_xs()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors::button())))
                    .child(
                        div()
                            .w(px(SMALL))
                            .flex_none()
                            .children(checked.then(|| icon(scope, AppIcon::Confirm, SMALL))),
                    )
                    .child(title.clone())
                    .child(scope.control_selected("menuitem", &title, true, None, checked))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        close(window, cx);
                        choose(n, window, cx);
                    })
                    .into_any_element()
            }
        };
        list = list.row(row, current);
    }
    list.into_any_element()
}
