//! The Keyboard Slot sheet (slice 10n Task 6; Swift `KeySlotSheet`,
//! `S/SequenceSidebar.swift:150-186`): the title, one field for the key,
//! the toggles ⌃ ⌥ ⇧ ⌘, the problem line (in the error colour) while the
//! draft is refused, `Cancel` and `Save` (the default), 320 wide. Save
//! writes the field into the document's draft and commits it against the
//! app's keymap; a clash keeps the sheet open. The draft names the
//! sequence it was opened on. Under the control channel nothing opens and
//! the status says so (Ruling 3).

use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, IntoElement, ParentElement,
    Styled, Window, div, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::sequences::KeySlotDraft;

use super::audio_format::toggle;
use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The sheet's title (`S/SequenceSidebar.swift:166`).
pub const TITLE: &str = "Keyboard Slot";
/// The field's placeholder (`:168`).
pub const KEY_PLACEHOLDER: &str = "Key (empty clears the slot)";
/// Keyboard Slot… under the control channel.
pub const SLOT_ON_CHANNEL: &str = "Keyboard Slot opens a sheet: use the sequence menu by hand.";
const WIDTH: f32 = 320.;

/// The Keyboard Slot sheet of document `doc`; its draft is the
/// document's.
pub struct KeySlotSheet {
    doc: DocId,
    field: Entity<TextInput>,
}

/// Changes the document's draft with `f`, and draws again.
fn edit(doc: DocId, cx: &mut App, f: impl FnOnce(&mut KeySlotDraft)) {
    AppState::global(cx).update(cx, |s, cx| {
        s.store.with_document(doc, |d, _| {
            if let Some(mut draft) = d.slot_draft().cloned() {
                f(&mut draft);
                d.set_slot_draft(draft);
            }
        });
        cx.notify();
    });
}

impl KeySlotSheet {
    /// Save: the field into the draft, committed against the keymap;
    /// true when the draft went (no clash).
    fn save(&self, cx: &mut App) -> bool {
        let key = self.field.read(cx).text().to_owned();
        let doc = self.doc;
        let keymap = AppState::global(cx).read(cx).keys.keymap().clone();
        AppState::global(cx).update(cx, |s, cx| {
            let done = s
                .store
                .with_document(doc, |d, _| {
                    if let Some(mut draft) = d.slot_draft().cloned() {
                        draft.key = key;
                        d.set_slot_draft(draft);
                    }
                    d.commit_slot(&keymap);
                    d.slot_draft().is_none()
                })
                .unwrap_or(true);
            cx.notify();
            done
        })
    }
}

impl Sheet for KeySlotSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let doc = self.doc;
        let draft = AppState::global(cx)
            .read(cx)
            .store
            .document(doc)
            .and_then(|d| d.slot_draft().cloned());
        let (control, option, shift, command, problem) = draft
            .map_or((false, false, false, false, None), |d| {
                (d.control, d.option, d.shift, d.command, d.problem)
            });
        let text = self.field.read(cx).text().to_owned();
        let focused = self.field.focus_handle(cx).is_focused(window);
        let flag = |id: usize,
                    title: &'static str,
                    on: bool,
                    set: fn(&mut KeySlotDraft, bool),
                    scope: &mut RegistryScope| {
            toggle(
                ("key-slot-toggle", id),
                title,
                title,
                on,
                true,
                scope,
                move |_, cx| edit(doc, cx, |d| set(d, !on)),
            )
        };
        let toggles = div()
            .flex()
            .flex_row()
            .gap_4()
            .child(flag(0, "\u{2303}", control, |d, v| d.control = v, scope))
            .child(flag(1, "\u{2325}", option, |d, v| d.option = v, scope))
            .child(flag(2, "\u{21E7}", shift, |d, v| d.shift = v, scope))
            .child(flag(3, "\u{2318}", command, |d, v| d.command = v, scope));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .relative()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(colors::text()))
                    .child(TITLE)
                    .child(scope.control("text", TITLE, true)),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(self.field.clone())
                    .child(scope.control_with(
                        "textfield",
                        KEY_PLACEHOLDER,
                        true,
                        Some(&text),
                        focused,
                    )),
            )
            .child(toggles)
            .children(problem.map(|p| {
                div()
                    .relative()
                    .text_color(rgb(colors::error()))
                    .child(p.clone())
                    .child(scope.control("text", &p, true))
            }))
            .into_any_element()
    }

    fn buttons(&self, _: &App) -> Vec<SheetButton> {
        vec![
            SheetButton::new("Cancel", ButtonRole::Cancel),
            SheetButton::new("Save", ButtonRole::Default),
        ]
    }

    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        vec![self.field.focus_handle(cx)]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            return self.save(cx);
        }
        let doc = self.doc;
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| d.cancel_slot());
            cx.notify();
        });
        true
    }

    fn width(&self) -> f32 {
        WIDTH
    }
}

/// Keyboard Slot… on sequence `seq`: starts the draft and shows the sheet
/// over `view`'s window, its field taking the keyboard. Under the control
/// channel it opens nothing and sets [`SLOT_ON_CHANNEL`]. Nothing shows
/// while another sheet is up.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    seq: u64,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if crate::control::channel_on(cx) {
        view.with_model(cx, |d| d.set_status(Some(SLOT_ON_CHANNEL.to_owned())));
        return;
    }
    if view.sheet_label().is_some() {
        return;
    }
    let key = view
        .with_model(cx, |d| {
            d.begin_slot(seq);
            d.slot_draft().map(|s| s.key.clone())
        })
        .flatten();
    let Some(key) = key else { return };
    let field = cx.new(|cx| TextInput::new(KEY_PLACEHOLDER, cx).with_text(&key));
    let focus = field.focus_handle(cx);
    let sheet = KeySlotSheet {
        doc: view.doc(),
        field,
    };
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        window.focus(&focus, cx);
    } else {
        view.with_model(cx, |d| d.cancel_slot());
    }
}
