//! The Reference sheet (slice 10m Task 5; Swift `ReferenceSheet`,
//! `S/ReferenceSheet.swift`): Parameters… on a reference block edits its
//! per-use length, repeats and transpose. The draft lives in the
//! document (`edit_reference`); Apply sends it, Cancel drops it. Under
//! the control channel nothing opens and the status says so (Ruling 6).

use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div, rgb};
use vizdaw_app::DocId;
use vizdaw_app::references::ReferenceDraft;
use vizdaw_ffi::blocks::BlockRow;

use super::audio_format::toggle;
use crate::app_state::AppState;
use crate::controls::stepper::{Range, stepper_buttons};
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::transport_bar::colors;

/// The sheet's label, the checklist's row name.
pub const LABEL: &str = "Reference";
/// Parameters… under the control channel.
pub const ON_CHANNEL: &str = "Parameters opens a sheet: use the block menu by hand.";
const WIDTH: f32 = 340.;

/// The Reference sheet of document `doc`; its draft is the document's.
pub struct ReferenceSheet {
    doc: DocId,
}

/// Changes the document's draft with `f`, and draws again.
fn edit(doc: DocId, cx: &mut App, f: impl FnOnce(&mut ReferenceDraft)) {
    AppState::global(cx).update(cx, |s, cx| {
        s.store.with_document(doc, |d, _| {
            if let Some(mut draft) = d.reference_draft().cloned() {
                f(&mut draft);
                d.set_reference_draft(Some(draft));
            }
        });
        cx.notify();
    });
}

fn line(t: &str, enabled: bool, scope: &mut RegistryScope) -> gpui::Div {
    div()
        .relative()
        .text_color(rgb(if enabled {
            colors::text()
        } else {
            colors::disabled()
        }))
        .child(t.to_owned())
        .child(scope.control("text", t, true))
}

impl Sheet for ReferenceSheet {
    fn label(&self) -> String {
        LABEL.to_owned()
    }

    fn render(&mut self, scope: &mut RegistryScope, _: &mut Window, cx: &mut App) -> AnyElement {
        let doc = self.doc;
        let draft = AppState::global(cx)
            .read(cx)
            .store
            .document(doc)
            .and_then(|d| d.reference_draft().cloned())
            .unwrap_or(ReferenceDraft {
                event: 0,
                use_sequence_length: true,
                length_beats: 1,
                fill: false,
                loops: 1,
                transpose: 0,
            });
        let flip = |id: usize, title: &str, on: bool, scope: &mut RegistryScope| {
            toggle(
                ("reference-toggle", id),
                title,
                title,
                on,
                true,
                scope,
                move |window, cx| {
                    edit(doc, cx, |d| {
                        if id == 0 {
                            d.use_sequence_length = !d.use_sequence_length;
                        } else {
                            d.fill = !d.fill;
                        }
                    });
                    window.refresh();
                },
            )
        };
        // A stepper over `min..=max`; frozen (both buttons off) when not
        // `enabled`.
        let step = |name: &str,
                    shown: String,
                    min: i64,
                    max: i64,
                    value: i64,
                    enabled: bool,
                    set: fn(&mut ReferenceDraft, i64),
                    scope: &mut RegistryScope| {
            let range = if enabled {
                Range { min, max, step: 1 }
            } else {
                Range {
                    min: value,
                    max: value,
                    step: 1,
                }
            };
            let buttons = stepper_buttons(name, range, value, scope, move |v, window, cx| {
                edit(doc, cx, |d| set(d, v));
                window.refresh();
            });
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(line(&shown, enabled, scope)))
                .child(buttons)
        };
        let use_len = flip(
            0,
            "Use the sequence's length",
            draft.use_sequence_length,
            scope,
        );
        let length = step(
            "Length",
            format!("Length: {} beats", draft.length_beats),
            1,
            9_999,
            draft.length_beats,
            !draft.use_sequence_length,
            |d, v| d.length_beats = v,
            scope,
        );
        let fill = flip(1, "Fill the length with repeats", draft.fill, scope);
        let repeats = step(
            "Repeats",
            format!("Repeats: {}", draft.loops),
            1,
            999,
            draft.loops,
            !draft.fill,
            |d, v| d.loops = v,
            scope,
        );
        let transpose = step(
            "Transpose",
            format!("Transpose: {} semitones", draft.transpose),
            -48,
            48,
            draft.transpose,
            true,
            |d, v| d.transpose = v,
            scope,
        );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(use_len)
            .child(length)
            .child(fill)
            .child(repeats)
            .child(transpose)
            .into_any_element()
    }

    fn buttons(&self, _: &App) -> Vec<SheetButton> {
        vec![
            SheetButton::new("Cancel", ButtonRole::Cancel),
            SheetButton::new("Apply", ButtonRole::Default),
        ]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        let doc = self.doc;
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| {
                if index == 1 {
                    d.commit_reference();
                } else {
                    d.set_reference_draft(None);
                }
            });
            cx.notify();
        });
        true
    }

    fn width(&self) -> f32 {
        WIDTH
    }
}

/// Parameters… on reference `block` of track `lane`: starts the draft and
/// shows the sheet over `view`'s window. Under the control channel it
/// opens nothing and sets [`ON_CHANNEL`]. Nothing shows while another
/// sheet is up.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    lane: u64,
    block: &BlockRow,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if crate::control::channel_on(cx) {
        view.with_model(cx, |d| d.set_status(Some(ON_CHANNEL.to_owned())));
        return;
    }
    if view.sheet_label().is_some() {
        return;
    }
    let started = view
        .with_model(cx, |d| {
            d.edit_reference(lane, block);
            d.reference_draft().is_some()
        })
        .unwrap_or(false);
    if !started {
        return;
    }
    let sheet = ReferenceSheet { doc: view.doc() };
    if view.show_sheet(Box::new(sheet), window, cx).is_err() {
        view.with_model(cx, |d| d.set_reference_draft(None));
    }
}
