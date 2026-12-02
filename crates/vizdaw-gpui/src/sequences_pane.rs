//! The left pane's Sequences view (Swift `SequenceSidebar`,
//! `S/SequenceSidebar.swift`): a scrolling list in two sections,
//! "Top-level" and "Used as reference", each row the sequence's name, its
//! comment, its keyboard slot and how many references use it. A click
//! shows the sequence; a double-click on the name turns it into a field
//! (Return and focus loss commit, Escape cancels). The field goes when the
//! model's rename ends from anywhere else.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Entity, Focusable, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
    rgb,
};
use vizdaw_app::sequences::{Section, key_slot_text};
use vizdaw_ffi::snapshot::SeqRow;

use crate::registry::RegistryScope;
use crate::sheet_host::with_help;
use crate::shell::DocumentWindow;
use crate::text_input::{TextInput, TextInputEvent};
use crate::transport_bar::colors;

/// The slot text's help (`S/SequenceSidebar.swift:105`).
pub const KEY_SLOT_HELP: &str = "Keyboard slot";
/// The rename field's placeholder (`:81`).
pub const NAME_PLACEHOLDER: &str = "Name";

/// The use count's help (`:112`).
pub fn uses_help(n: u32) -> String {
    format!("Used by {n} reference(s)")
}

/// A row's value in the tree: its comment, slot and uses, as they show.
pub fn row_value(r: &SeqRow) -> String {
    let mut parts = vec![];
    if !r.comment.is_empty() {
        parts.push(r.comment.clone());
    }
    let slot = key_slot_text(r.keyboard_slot.as_ref());
    if !slot.is_empty() {
        parts.push(slot);
    }
    if r.use_count > 0 {
        parts.push(uses_help(r.use_count));
    }
    parts.join(", ")
}

/// The open rename field.
struct RenameEdit {
    seq: u64,
    field: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

/// The pane's state in a window.
#[derive(Default)]
pub(crate) struct PaneState {
    rename: Option<RenameEdit>,
}

/// What the list draws, read from the model before drawing.
struct Shown {
    sections: [(Section, Vec<SeqRow>); 2],
    selected: Option<u64>,
}

pub(crate) fn render(
    view: &mut DocumentWindow,
    scope: &mut RegistryScope,
    _window: &mut Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let shown = view
        .read_model(cx, |d| Shown {
            sections: [
                (Section::TopLevel, d.top_level()),
                (Section::Referenced, d.referenced()),
            ],
            selected: d.selected_seq(),
        })
        .unwrap_or(Shown {
            sections: [(Section::TopLevel, vec![]), (Section::Referenced, vec![])],
            selected: None,
        });
    let renaming = view.sequences.rename.as_ref();
    let mut list = div()
        .id("sequences")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .py(px(4.));
    for (section, rows) in &shown.sections {
        list = list.child(
            div()
                .relative()
                .px(px(8.))
                .py(px(3.))
                .text_xs()
                .text_color(rgb(colors::dim()))
                .child(section.title())
                .child(scope.control("header", section.title(), true)),
        );
        for r in rows {
            let id = r.id;
            let selected = shown.selected == Some(id);
            let field = renaming.filter(|e| e.seq == id).map(|e| &e.field);
            let mut name_col = div().flex().flex_col().flex_1().min_w_0();
            name_col = match field {
                Some(field) => {
                    let text = field.read(cx).text().to_owned();
                    name_col
                        .text_color(rgb(colors::field_text()))
                        .child(field.clone())
                        .child(scope.control_with(
                            "textfield",
                            NAME_PLACEHOLDER,
                            true,
                            Some(&text),
                            true,
                        ))
                }
                None => name_col.child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(r.name.clone()),
                ),
            };
            if !r.comment.is_empty() {
                name_col = name_col.child(
                    div()
                        .text_xs()
                        .text_color(rgb(colors::dim()))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(r.comment.clone()),
                );
            }
            let mut line = div()
                .id(("sequence", id))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(3.))
                .text_sm()
                .text_color(rgb(colors::text()))
                .cursor_pointer()
                .when(selected, |d| {
                    d.bg(rgb(colors::accent()))
                        .text_color(rgb(colors::on_accent()))
                })
                .child(name_col);
            if r.keyboard_slot.is_some() {
                let slot = key_slot_text(r.keyboard_slot.as_ref());
                line = line.child(with_help(
                    div()
                        .id(("sequence-slot", id))
                        .relative()
                        .flex_none()
                        .text_xs()
                        .child(slot.clone())
                        .child(scope.control_with("text", &slot, true, Some(KEY_SLOT_HELP), false)),
                    KEY_SLOT_HELP,
                ));
            }
            if r.use_count > 0 {
                let n = r.use_count;
                let help = uses_help(n);
                line = line.child(with_help(
                    div()
                        .id(("sequence-uses", id))
                        .relative()
                        .flex_none()
                        .px(px(6.))
                        .rounded(px(8.))
                        .bg(rgb(colors::button()))
                        .text_color(rgb(colors::text()))
                        .text_xs()
                        .child(n.to_string())
                        .child(scope.control_with(
                            "text",
                            &n.to_string(),
                            true,
                            Some(&help),
                            false,
                        )),
                    help,
                ));
            }
            line = line
                .child(scope.control_selected("row", &r.name, true, Some(&row_value(r)), selected))
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    // A click inside the open field is the field's.
                    if this.sequences.rename.as_ref().is_some_and(|x| x.seq == id) {
                        return;
                    }
                    this.end_sequence_rename(true, window, cx);
                    if e.click_count() >= 2 {
                        this.begin_sequence_rename(id, window, cx);
                    } else {
                        this.with_model(cx, |d| d.choose(Some(id)));
                    }
                }));
            list = list.child(line);
        }
    }
    list.into_any_element()
}

impl DocumentWindow {
    /// Starts the rename of `seq` in its row: a rename already open is
    /// committed first, then the field holds the name, focused with its
    /// text selected. The bare transport keys wait while it is typed.
    pub(crate) fn begin_sequence_rename(
        &mut self,
        seq: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_sequence_rename(true, window, cx);
        let name = self
            .read_model(cx, |d| {
                d.snapshot()
                    .sequences
                    .iter()
                    .find(|q| q.id == seq)
                    .map(|q| q.name.clone())
            })
            .flatten();
        let Some(name) = name else {
            return;
        };
        self.with_model(cx, |d| d.begin_rename(seq));
        let field = cx.new(|cx| TextInput::new(NAME_PLACEHOLDER, cx).with_text(&name));
        let focus = field.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(&field, window, |this, _, e, window, cx| match e {
                TextInputEvent::Confirm => this.end_sequence_rename(true, window, cx),
                TextInputEvent::Cancel => this.end_sequence_rename(false, window, cx),
                TextInputEvent::Tab | TextInputEvent::BackTab => {}
            }),
            // The draft follows every change, a blank one too.
            cx.observe(&field, |this, field, cx| {
                let text = field.read(cx).text().to_owned();
                this.with_model(cx, |d| d.set_rename_draft(&text));
            }),
            cx.on_blur(&focus, window, |this, window, cx| {
                this.end_sequence_rename(true, window, cx)
            }),
        ];
        window.focus(&focus, cx);
        self.sequences.rename = Some(RenameEdit {
            seq,
            field,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// Ends the open rename: commits it (a blank or unchanged name sends
    /// nothing) or cancels it. The field goes; the keyboard returns to the
    /// window unless focus moved elsewhere.
    pub(crate) fn end_sequence_rename(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.sequences.rename.take() else {
            return;
        };
        let focus = edit.field.focus_handle(cx);
        let text = edit.field.read(cx).text().to_owned();
        self.with_model(cx, |d| {
            if commit {
                d.set_rename_draft(&text);
                d.commit_rename();
            } else {
                d.cancel_rename();
            }
        });
        if window.focused(cx).is_none_or(|f| f == focus) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The model changed: a field whose rename the model no longer holds
    /// (committed elsewhere, or dropped by an edit) goes.
    pub(crate) fn follow_sequence_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.sequences.rename else {
            return;
        };
        let seq = edit.seq;
        let open = self
            .read_model(cx, |d| d.renaming_seq() == Some(seq))
            .unwrap_or(false);
        if !open {
            let edit = self.sequences.rename.take();
            if let Some(edit) = edit {
                let focus = edit.field.focus_handle(cx);
                if window.focused(cx).is_none_or(|f| f == focus) {
                    window.focus(&self.focus, cx);
                }
            }
            cx.notify();
        }
    }
}
