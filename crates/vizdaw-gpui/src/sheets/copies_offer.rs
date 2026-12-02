//! "Remove Old Co-Producer Copies?" (slice 10j Task 4; plan 8b Ruling 8,
//! Swift `S/CopiesOfferSheet.swift`), after Compact from the Media Pool: one
//! checkbox per copy, oldest first, none ticked, in a list labelled "Old
//! Co-Producer copies", the card 520 wide. `Keep All` is Return and Esc and
//! sends nothing; `Remove Selected` (destructive) is off until a copy is
//! ticked, and sends only what was ticked. Its answer is the problem lines,
//! which the window shows as its report.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div, px, rgb};
use vizdaw_app::DocId;
use vizdaw_app::media_pool::CopiesOffer;

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::sheets::audio_format::toggle;
use crate::transport_bar::colors;

/// The title (`S/CopiesOfferSheet.swift:14`).
pub const TITLE: &str = "Remove Old Co-Producer Copies?";
/// The list's accessibility label (`:48`).
pub const LIST: &str = "Old Co-Producer copies";
const KEEP_ALL: &str = "Keep All";
const REMOVE_SELECTED: &str = "Remove Selected";
/// The card's width (`:68`).
const WIDTH: f32 = 520.;

/// The offer in a window's sheet.
pub struct CopiesOfferSheet {
    doc: DocId,
    offer: Rc<RefCell<CopiesOffer>>,
    /// The problem lines of Remove Selected; dropped unanswered by Keep All
    /// or a closing window.
    answer: Option<oneshot::Sender<Vec<String>>>,
}

impl CopiesOfferSheet {
    /// The sheet for `offer` on document `doc`, and its answer.
    pub fn new(doc: DocId, offer: CopiesOffer) -> (Self, oneshot::Receiver<Vec<String>>) {
        let (tx, rx) = oneshot::channel();
        (
            CopiesOfferSheet {
                doc,
                offer: Rc::new(RefCell::new(offer)),
                answer: Some(tx),
            },
            rx,
        )
    }
}

impl Sheet for CopiesOfferSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn render(&mut self, scope: &mut RegistryScope, _: &mut Window, _: &mut App) -> AnyElement {
        let offer = self.offer.borrow();
        let message = offer.message();
        let mut head = scope.container();
        let mut list_scope = scope.container();
        let rows: Vec<AnyElement> = offer
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let label = format!("{}, {}", r.name, r.size);
                let (shared, name) = (self.offer.clone(), r.name.clone());
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(toggle(
                        ("copies-offer-row", i),
                        &format!("{}  {}", r.name, r.size),
                        &label,
                        r.chosen,
                        true,
                        &mut list_scope,
                        move |window, _| {
                            shared.borrow_mut().toggle(&name);
                            window.refresh();
                        },
                    )))
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .relative()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(TITLE)
                    .child(head.control("text", TITLE, true)),
            )
            .child(
                div()
                    .relative()
                    .text_color(rgb(colors::dim()))
                    .child(message.clone())
                    .child(head.control("text", &message, true)),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_h(px(80.))
                    .max_h(px(260.))
                    .overflow_hidden()
                    .children(rows)
                    .child(list_scope.this("list", LIST, true)),
            )
            .into_any_element()
    }

    fn buttons(&self, _: &App) -> Vec<SheetButton> {
        let remove = SheetButton::new(REMOVE_SELECTED, ButtonRole::Destructive);
        vec![
            SheetButton::new(KEEP_ALL, ButtonRole::DefaultCancel),
            if self.offer.borrow().can_remove() {
                remove
            } else {
                remove.disabled()
            },
        ]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            let doc = self.doc;
            let offer = self.offer.borrow().clone();
            let lines = AppState::global(cx)
                .read(cx)
                .store
                .document(doc)
                .map(|d| offer.remove(d));
            if let (Some(lines), Some(tx)) = (lines, self.answer.take()) {
                tx.send(lines).ok();
            }
        }
        true
    }

    fn width(&self) -> f32 {
        WIDTH
    }
}
