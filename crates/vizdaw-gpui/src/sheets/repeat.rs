//! Edit > Repeat (⌘K): how many copies of the selection to put after it,
//! one after another (owner, 2026-12-23). The selection is read at OK, in
//! the sheet's own document; a count that is no number from 1 to 99 is an
//! alert and copies nothing. Under the control channel no sheet shows;
//! `edit.repeat` takes `count`.

use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, IntoElement, ParentElement,
    Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::clipboard::{BAD_COUNT, REPEAT_DIALOG as TITLE, parse_count};

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// What the sheet asks.
const MESSAGE: &str = "Put copies of the selection after it, one after another.";
/// The field's label.
pub const LABEL: &str = "Copies";
/// The OK button's title.
const OK: &str = "Repeat";
const CANCEL: &str = "Cancel";

/// The Repeat sheet of document `doc`.
pub struct RepeatSheet {
    doc: DocId,
    count: Entity<TextInput>,
}

impl RepeatSheet {
    pub fn new(doc: DocId, cx: &mut App) -> Self {
        let count = cx.new(|cx| TextInput::new(LABEL, cx).with_text("1"));
        RepeatSheet { doc, count }
    }

    /// OK: the typed count, read now, on the sheet's own document.
    fn repeat(&self, cx: &mut App) {
        let count = parse_count(self.count.read(cx).text());
        let doc = self.doc;
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| match count {
                None => d.alert = Some(AlertItem::new(TITLE, BAD_COUNT)),
                Some(count) => {
                    // The refusal is already in the status line.
                    let _ = d.repeat_selection(count);
                }
            });
            cx.notify();
        });
    }
}

impl Sheet for RepeatSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let text = self.count.read(cx).text().to_owned();
        let focused = self.count.focus_handle(cx).is_focused(window);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .relative()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(TITLE)
                    .child(scope.control("text", TITLE, true)),
            )
            .child(
                div()
                    .relative()
                    .text_color(rgb(colors::text()))
                    .child(MESSAGE)
                    .child(scope.control("text", MESSAGE, true)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(colors::text()))
                            .child(LABEL),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(120.))
                            .child(self.count.clone())
                            .child(scope.control_with(
                                "textfield",
                                LABEL,
                                true,
                                Some(&text),
                                focused,
                            )),
                    ),
            )
            .into_any_element()
    }

    fn buttons(&self, _: &App) -> Vec<SheetButton> {
        vec![
            SheetButton::new(CANCEL, ButtonRole::Cancel),
            SheetButton::new(OK, ButtonRole::Default),
        ]
    }

    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        vec![self.count.focus_handle(cx)]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            self.repeat(cx);
        }
        true
    }
}

/// Edit › Repeat: the sheet on `view`'s window, its field taking
/// the keyboard (none while another sheet is up, or under the control
/// channel).
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if crate::control::channel_on(cx) || view.sheet_label().is_some() {
        return;
    }
    let sheet = RepeatSheet::new(view.doc(), cx);
    let field = sheet.count.focus_handle(cx);
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        window.focus(&field, cx);
    }
}
