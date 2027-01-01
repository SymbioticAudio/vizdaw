//! Bounce in Place's question: a plug-in or a file is missing, and the bounce
//! can do without it. `Cancel` starts nothing; `Bounce` (the default) bounces
//! what was asked for, whatever is selected by then. Under the control
//! channel no sheet shows; the commands take `without_missing`.

use gpui::{
    AnyElement, App, Context, FocusHandle, IntoElement, ParentElement, Styled, Window, div, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::bounce_in_place::{TITLE, start};
use vizdaw_ffi::InPlaceRequestRow;

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::shell::DocumentWindow;
use crate::transport_bar::colors;

/// The question of document `doc`.
pub struct BounceInPlaceSheet {
    doc: DocId,
    request: InPlaceRequestRow,
    question: String,
}

impl Sheet for BounceInPlaceSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn render(&mut self, scope: &mut RegistryScope, _: &mut Window, _: &mut App) -> AnyElement {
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
                    .child(self.question.clone())
                    .child(scope.control("text", &self.question, true)),
            )
            .into_any_element()
    }

    fn buttons(&self, _: &App) -> Vec<SheetButton> {
        vec![
            SheetButton::new("Cancel", ButtonRole::Cancel),
            SheetButton::new("Bounce", ButtonRole::Default),
        ]
    }

    fn focus_order(&self, _: &App) -> Vec<FocusHandle> {
        vec![]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            let (doc, request) = (self.doc, self.request.clone());
            AppState::global(cx).update(cx, |s, cx| {
                s.store.with_document(doc, |d, _| {
                    if let Err(e) = start(d, request, true) {
                        d.set_status(Some(e.message));
                    }
                });
                cx.notify();
            });
        }
        true
    }
}

/// Asks the question that the last start left, if any, on `view`'s window
/// (not while another sheet is up).
pub fn show(view: &mut DocumentWindow, window: &mut Window, cx: &mut Context<DocumentWindow>) {
    let asked = view.with_model(cx, |d| d.take_bounce_question()).flatten();
    if crate::control::channel_on(cx) || view.sheet_label().is_some() {
        return;
    }
    if let Some((request, question)) = asked {
        let sheet = BounceInPlaceSheet {
            doc: view.doc(),
            request,
            question,
        };
        let _ = view.show_sheet(Box::new(sheet), window, cx);
    }
}

/// A track header's or region menu's Bounce in Place of `request`. A refusal
/// is the status line.
pub fn bounce(
    view: &mut DocumentWindow,
    request: InPlaceRequestRow,
    window: &mut Window,
    cx: &mut Context<DocumentWindow>,
) {
    let asks = view.with_model(cx, |d| match start(d, request, false) {
        Err(e) if e.dialog.is_some() => true,
        Err(e) => {
            d.set_status(Some(e.message));
            false
        }
        Ok(_) => false,
    });
    if asks == Some(true) {
        show(view, window, cx);
    }
}
