//! Audio › Normalize… (slice 10g Task 5; Swift `normalize`,
//! `S/AppCommands.swift:509-519`, a `TextPanel`): the title "Normalize",
//! its message, one field labelled "Peak level in dB" holding the default
//! level, and `Cancel` and `Normalize` (the default). The field has the
//! keyboard with its text selected, so typing replaces it. OK reads the
//! level: a bad one is Swift's alert "Normalize" and normalizes nothing; a
//! good one normalizes the selection of the sheet's own document as it is
//! at OK, off the UI thread (Ruling 2). Under the control channel no sheet
//! shows (`peak_db` answers the dialog).

use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, IntoElement, ParentElement,
    Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::region_commands::{
    DEFAULT_PEAK_DB, NORMALIZE_BAD_LEVEL, NORMALIZE_LABEL, NORMALIZE_MESSAGE, NORMALIZE_TITLE,
    parse_peak,
};

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The OK button's title (`S/AppCommands.swift:516`).
const OK: &str = "Normalize";
const CANCEL: &str = "Cancel";

/// The Normalize… sheet of document `doc`.
pub struct NormalizeSheet {
    doc: DocId,
    level: Entity<TextInput>,
}

impl NormalizeSheet {
    pub fn new(doc: DocId, cx: &mut App) -> Self {
        let text = DEFAULT_PEAK_DB.to_string();
        let level = cx.new(|cx| TextInput::new(NORMALIZE_LABEL, cx).with_text(&text));
        NormalizeSheet { doc, level }
    }

    /// OK: the typed level, read now, on the sheet's own document.
    fn normalize(&self, cx: &mut App) {
        let peak = parse_peak(self.level.read(cx).text());
        let doc = self.doc;
        AppState::global(cx).update(cx, |s, cx| {
            // `with_document` starts the measure it queued.
            s.store.with_document(doc, |d, _| match peak {
                None => d.alert = Some(AlertItem::new(NORMALIZE_TITLE, NORMALIZE_BAD_LEVEL)),
                Some(peak) => {
                    let events = d.acted_selection().events.clone();
                    if let Err(message) = d.normalize_events(&events, peak) {
                        d.set_status(Some(message));
                    }
                }
            });
            cx.notify();
        });
    }
}

impl Sheet for NormalizeSheet {
    fn label(&self) -> String {
        NORMALIZE_TITLE.to_owned()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let text = self.level.read(cx).text().to_owned();
        let focused = self.level.focus_handle(cx).is_focused(window);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .relative()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(NORMALIZE_TITLE)
                    .child(scope.control("text", NORMALIZE_TITLE, true)),
            )
            .child(
                div()
                    .relative()
                    .text_color(rgb(colors::text()))
                    .child(NORMALIZE_MESSAGE)
                    .child(scope.control("text", NORMALIZE_MESSAGE, true)),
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
                            .child(NORMALIZE_LABEL),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(120.))
                            .child(self.level.clone())
                            .child(scope.control_with(
                                "textfield",
                                NORMALIZE_LABEL,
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
        vec![self.level.focus_handle(cx)]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            self.normalize(cx);
        }
        true
    }
}

/// Audio › Normalize…: the sheet on `view`'s window, its field taking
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
    let sheet = NormalizeSheet::new(view.doc(), cx);
    let field = sheet.level.focus_handle(cx);
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        window.focus(&field, cx);
    }
}
