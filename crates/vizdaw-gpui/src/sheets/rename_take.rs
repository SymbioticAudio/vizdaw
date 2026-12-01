//! Takes › Rename “<take>”… (slice 10h Task 4; Swift `askTakeName`,
//! `S/DocumentView.swift:26-30`, a `TextPanel`): the title "Rename Take",
//! the message "A new name for “<take>”:", one field labelled "Take name"
//! holding the take's name, and `Cancel` and `Rename` (the default). The
//! field has the keyboard with its text selected, so typing replaces it.
//! OK renames the take in the sheet's own document, checked against the
//! track's takes at OK (`take_commands::rename`): a refusal shows in that
//! document's status line, and the sheet closes either way. Under the
//! control channel no sheet shows; `track.rename_take` takes `name`
//! (Ruling 3).

use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, IntoElement, ParentElement,
    Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::take_commands::{self, no_take, take_track};

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The sheet's title (`S/DocumentView.swift:28`).
pub const TITLE: &str = "Rename Take";
/// The field's label (`S/DocumentView.swift:29`).
pub const LABEL: &str = "Take name";
/// The OK button's title (`S/DocumentView.swift:28`).
const OK: &str = "Rename";
const CANCEL: &str = "Cancel";

/// "A new name for “`name`”:" (`S/DocumentView.swift:28`).
pub fn message(name: &str) -> String {
    format!("A new name for \u{201C}{name}\u{201D}:")
}

/// The Rename Take sheet of take `take` of track `lane` of sequence
/// `seq`, in document `doc`.
pub struct RenameTakeSheet {
    doc: DocId,
    seq: u64,
    lane: u64,
    take: u64,
    message: String,
    name: Entity<TextInput>,
}

impl RenameTakeSheet {
    fn new(doc: DocId, seq: u64, lane: u64, take: u64, current: &str, cx: &mut App) -> Self {
        let name = cx.new(|cx| TextInput::new(LABEL, cx).with_text(current));
        RenameTakeSheet {
            doc,
            seq,
            lane,
            take,
            message: message(current),
            name,
        }
    }

    /// OK: the typed name, on the sheet's own document, the take checked
    /// now (a refusal is that document's status line).
    fn rename(&self, cx: &mut App) {
        let name = self.name.read(cx).text().to_owned();
        let (doc, seq, lane, take) = (self.doc, self.seq, self.lane, self.take);
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| {
                // The refusal is already in the status line.
                let _ = take_commands::rename(d, seq, lane, take, &name);
            });
            cx.notify();
        });
    }
}

impl Sheet for RenameTakeSheet {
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
        vec![self.name.focus_handle(cx)]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            self.rename(cx);
        }
        true
    }
}

/// Takes › Rename…: the sheet on `view`'s window for take `take` of track
/// `lane` of sequence `seq`, its field taking the keyboard. A take that is
/// gone sets the status "There is no take <n> on this track." and shows
/// nothing; none shows while another sheet is up, or under the control
/// channel.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    seq: u64,
    lane: u64,
    take: u64,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if crate::control::channel_on(cx) || view.sheet_label().is_some() {
        return;
    }
    let current = view
        .with_model(cx, |d| {
            let name = take_track(d, seq, lane)
                .and_then(|l| l.takes.into_iter().find(|t| t.id == take))
                .map(|t| t.name);
            if name.is_none() {
                d.set_status(Some(no_take(take)));
            }
            name
        })
        .flatten();
    let Some(current) = current else { return };
    let sheet = RenameTakeSheet::new(view.doc(), seq, lane, take, &current, cx);
    let field = sheet.name.focus_handle(cx);
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        window.focus(&field, cx);
    }
}
