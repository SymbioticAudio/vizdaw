//! The left pane's Inspector (Swift `InspectorPane`, `S/PaneViews.swift:
//! 122-188`): a scrolling grid of rows, each a dim right-aligned label and
//! a one-line value. The Region name row is a box; a click turns it into a
//! field holding the region's own name (empty when it has none), whose
//! Enter renames the region, Escape leaves it, and focus loss commits (the
//! window's `onDisappear`). The field goes when its region is no longer
//! the one the inspector shows, committing to the region it was typed for.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div, px, rgb,
};
use vizdaw_app::inspector::{EMPTY_MESSAGE, InspectorRow, InspectorRowKind, REGION_NAME_LABEL};

use crate::panes;
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;
use crate::text_input::{TextInput, TextInputEvent};
use crate::transport_bar::colors;

/// The text-editing owner of the Region name field.
const OWNER: &str = "inspector-name";
/// The label column's width.
const LABEL_WIDTH: f32 = 84.;

/// An open Region name field.
pub(crate) struct NameEdit {
    /// The region the name is typed for.
    pub(crate) event: u64,
    pub(crate) field: Entity<TextInput>,
    /// The text the field began with: a Return on it renames nothing.
    initial: String,
    pub(crate) _subscriptions: Vec<Subscription>,
}

/// The pane's content: `rows`, or the note with none. `region` is the
/// Region name's (event, text, placeholder); `editing` is its open field.
pub(crate) fn render(
    rows: &[InspectorRow],
    region: Option<&(u64, String, String)>,
    editing: Option<&Entity<TextInput>>,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    if rows.is_empty() {
        return panes::note_view(EMPTY_MESSAGE, scope);
    }
    let mut grid = div()
        .id("inspector")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .py(px(6.));
    for row in rows {
        let label = div()
            .flex_none()
            .w(px(LABEL_WIDTH))
            .text_right()
            .text_color(rgb(colors::dim()))
            .child(row.label.clone());
        let line = div()
            .relative()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .min_h(px(22.))
            .text_xs()
            .text_color(rgb(colors::text()))
            .child(label);
        let line = match (row.kind, region) {
            (InspectorRowKind::RegionName, Some((event, text, placeholder))) => {
                let event = *event;
                let shown = if text.is_empty() { placeholder } else { text };
                let value = match editing {
                    Some(field) => field.read(cx).text().to_owned(),
                    None => shown.clone(),
                };
                let boxed = div().id("region-name").flex_1().min_w_0().h(px(20.));
                let boxed = match editing {
                    Some(field) => boxed
                        .text_color(rgb(colors::field_text()))
                        .child(field.clone()),
                    None => boxed
                        .flex()
                        .items_center()
                        .px(px(4.))
                        .rounded(px(3.))
                        .bg(rgb(colors::button()))
                        .cursor_text()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(text.is_empty(), |d| d.text_color(rgb(colors::dim())))
                        .child(shown.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.begin_region_name(event, window, cx)
                        })),
                };
                line.child(boxed).child(scope.control_with(
                    "textfield",
                    REGION_NAME_LABEL,
                    true,
                    Some(&value),
                    editing.is_some(),
                ))
            }
            _ => line
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(row.value.clone()),
                )
                .child(scope.control_with("text", &row.label, true, Some(&row.value), false)),
        };
        grid = grid.child(line);
    }
    grid.into_any_element()
}

impl DocumentWindow {
    /// A click on the Region name box: the field, holding the region's own
    /// name, focused. The bare transport keys wait while it is typed.
    pub(crate) fn begin_region_name(
        &mut self,
        event: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_region_name(true, window, cx);
        let Some((own, placeholder)) = self
            .read_model(cx, |d| {
                d.edited_region().filter(|r| r.row.id == event).map(|r| {
                    (
                        d.region_name_text(event),
                        r.media.map_or_else(|| "Region".to_owned(), |m| m.name),
                    )
                })
            })
            .flatten()
        else {
            return;
        };
        let field = cx.new(|cx| TextInput::new(&placeholder, cx).with_text(&own));
        let focus = field.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(&field, window, |this, _, e, window, cx| match e {
                TextInputEvent::Confirm => this.end_region_name(true, window, cx),
                TextInputEvent::Cancel => this.end_region_name(false, window, cx),
                TextInputEvent::Tab | TextInputEvent::BackTab => {}
            }),
            // The draft starts on the first keystroke, as Swift's does,
            // while the region is still shown: its base name is then right
            // even if the selection moves before the field ends.
            cx.observe(&field, move |this, field, cx| {
                let text = field.read(cx).text().to_owned();
                this.with_model(cx, |d| d.edit_region_name(event, &text));
            }),
            // Swift's `onDisappear` commits.
            cx.on_blur(&focus, window, |this, window, cx| {
                this.end_region_name(true, window, cx)
            }),
        ];
        window.focus(&focus, cx);
        self.with_model(cx, |d| d.begin_text_editing(OWNER));
        self.inspector_name = Some(NameEdit {
            event,
            field,
            initial: own,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// Ends the open field: its text renames the region it was typed for
    /// when `commit` (one undo step, nothing when unchanged). The keyboard
    /// returns to the window unless focus moved elsewhere.
    pub(crate) fn end_region_name(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.inspector_name.take() else {
            return;
        };
        let focus = edit.field.focus_handle(cx);
        let text = edit.field.read(cx).text().to_owned();
        let event = edit.event;
        let changed = commit && text != edit.initial;
        self.with_model(cx, |d| {
            d.end_text_editing(OWNER);
            if changed {
                d.edit_region_name(event, &text);
                d.commit_region_name();
            } else {
                d.cancel_region_name();
            }
        });
        if window.focused(cx).is_none_or(|f| f == focus) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The model changed: a field whose region is no longer the one the
    /// inspector shows (another selected, or the view gone) commits to its
    /// own region and goes (`S/PaneViews.swift:186`).
    pub(crate) fn follow_region_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.inspector_name else {
            return;
        };
        let event = edit.event;
        let current = self
            .read_model(cx, |d| {
                panes::shows_inspector(d)
                    .then(|| d.edited_region().map(|r| r.row.id))
                    .flatten()
            })
            .flatten();
        if current != Some(event) {
            self.end_region_name(true, window, cx);
        }
    }
}
