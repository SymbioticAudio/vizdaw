//! Rename… in the Media Pool (slice 10j Task 4; Swift
//! `MediaPoolWindow.rename`, `S/MediaPoolWindow.swift:177-184`, a
//! `TextPanel`): the title "Rename Media", the message "A new name for
//! “<name>”:", one field labelled "Media name" holding the name, and
//! `Cancel` and `Rename` (the default). The field has the keyboard with its
//! text selected, so typing replaces it. OK renames the item in the sheet's
//! own document (`media_pool::rename`: trimmed, checked, and sent only when
//! it differs from the name read then); a refusal is that document's status
//! line or alert, and the sheet closes either way.

use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, IntoElement, ParentElement,
    Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::media_pool as pool;

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The sheet's title (`S/MediaPoolWindow.swift:179`).
pub const TITLE: &str = "Rename Media";
/// The field's label (`:180`).
pub const LABEL: &str = "Media name";
/// The OK button's title (`:180`).
const OK: &str = "Rename";
const CANCEL: &str = "Cancel";

/// "A new name for “`name`”:" (`:180`).
pub fn message(name: &str) -> String {
    format!("A new name for \u{201C}{name}\u{201D}:")
}

/// The Rename Media sheet of item `media` of document `doc`.
pub struct RenameMediaSheet {
    doc: DocId,
    media: u64,
    message: String,
    name: Entity<TextInput>,
}

impl RenameMediaSheet {
    fn new(doc: DocId, media: u64, current: &str, cx: &mut App) -> Self {
        let name = cx.new(|cx| TextInput::new(LABEL, cx).with_text(current));
        RenameMediaSheet {
            doc,
            media,
            message: message(current),
            name,
        }
    }

    /// The field, which takes the keyboard when the sheet shows.
    pub fn field(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }

    /// OK: the typed name, on the sheet's own document.
    fn rename(&self, cx: &mut App) {
        let name = self.name.read(cx).text().to_owned();
        let (doc, media) = (self.doc, self.media);
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| {
                // A refusal is already the status line or the alert.
                pool::rename(d, media, &name);
            });
            cx.notify();
        });
    }
}

impl Sheet for RenameMediaSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let text = self.name.read(cx).text().to_owned();
        let focused = self.name.focus_handle(cx).is_focused(window);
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
                    .child(self.message.clone())
                    .child(scope.control("text", &self.message, true)),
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
                        div().relative().w(px(240.)).child(self.name.clone()).child(
                            scope.control_with("textfield", LABEL, true, Some(&text), focused),
                        ),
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
        vec![self.field(cx)]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            self.rename(cx);
        }
        true
    }
}

/// The Rename Media sheet for item `media` named `name` in document `doc`,
/// and the field that takes the keyboard. The pool window and the pane's
/// document window show the same sheet.
pub fn sheet(doc: DocId, media: u64, name: &str, cx: &mut App) -> (Box<dyn Sheet>, FocusHandle) {
    let sheet = RenameMediaSheet::new(doc, media, name, cx);
    let field = sheet.field(cx);
    (Box::new(sheet), field)
}
