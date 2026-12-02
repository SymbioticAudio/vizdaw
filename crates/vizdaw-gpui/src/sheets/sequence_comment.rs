//! The Comment sheet (slice 10n Task 6; Swift `CommentSheet`,
//! `S/SequenceSidebar.swift:127-148`): the title "Comment", one field
//! 320 wide holding the sequence's comment, `Cancel` and `Save` (the
//! default). The draft lives in the document (`begin_comment`) and names
//! the sequence it was opened on, so Save applies there whatever is shown
//! by then. Under the control channel nothing opens and the status says
//! so (Ruling 3).

use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, IntoElement, ParentElement,
    Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The sheet's title (`S/SequenceSidebar.swift:135`).
pub const TITLE: &str = "Comment";
/// Comment… under the control channel.
pub const COMMENT_ON_CHANNEL: &str = "Comment opens a sheet: use the sequence menu by hand.";

/// The Comment sheet of document `doc`; its draft is the document's.
pub struct CommentSheet {
    doc: DocId,
    field: Entity<TextInput>,
}

impl CommentSheet {
    /// Save (the field into the draft, committed) or drop the draft.
    fn finish(&self, save: bool, cx: &mut App) {
        let text = self.field.read(cx).text().to_owned();
        let doc = self.doc;
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| {
                if save {
                    d.set_comment_text(&text);
                    d.commit_comment();
                } else {
                    d.cancel_comment();
                }
            });
            cx.notify();
        });
    }
}

impl Sheet for CommentSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let text = self.field.read(cx).text().to_owned();
        let focused = self.field.focus_handle(cx).is_focused(window);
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
                    .w(px(320.))
                    .child(self.field.clone())
                    .child(scope.control_with("textfield", TITLE, true, Some(&text), focused)),
            )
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
        self.finish(index == 1, cx);
        true
    }
}

/// Comment… on sequence `seq`: starts the draft and shows the sheet over
/// `view`'s window, its field taking the keyboard. Under the control
/// channel it opens nothing and sets [`COMMENT_ON_CHANNEL`]. Nothing shows
/// while another sheet is up.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    seq: u64,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if crate::control::channel_on(cx) {
        view.with_model(cx, |d| d.set_status(Some(COMMENT_ON_CHANNEL.to_owned())));
        return;
    }
    if view.sheet_label().is_some() {
        return;
    }
    let text = view
        .with_model(cx, |d| {
            d.begin_comment(seq);
            d.comment_draft().map(|c| c.text.clone())
        })
        .flatten();
    let Some(text) = text else { return };
    let field = cx.new(|cx| TextInput::new(TITLE, cx).with_text(&text));
    let focus = field.focus_handle(cx);
    let sheet = CommentSheet {
        doc: view.doc(),
        field,
    };
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        window.focus(&focus, cx);
    } else {
        view.with_model(cx, |d| d.cancel_comment());
    }
}
