//! Region menu > Rename… (slice midi-regions Task 12): the title "Rename
//! Region", the message "A new name for “<region>”:" ("Region" for an
//! unnamed one), one field labelled "Region name" holding the region's
//! name, and `Cancel` and `Rename` (the default), as the Rename Take
//! sheet. OK renames the region in the sheet's own document through
//! `RegionEdit::SetName` (a blank name clears it): one undo step, and a
//! refusal shows in that document's status line. Under the control
//! channel no sheet shows; `region.rename` takes `name`.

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

/// The sheet's title .
pub const TITLE: &str = "Rename Region";
/// The field's label .
pub const LABEL: &str = "Region name";
/// The OK button's title .
const OK: &str = "Rename";
const CANCEL: &str = "Cancel";

/// "A new name for “`name`”:" ("Region" when unnamed).
pub fn message(name: &str) -> String {
    let name = if name.is_empty() { "Region" } else { name };
    format!("A new name for \u{201C}{name}\u{201D}:")
}

/// The Rename Region sheet of region `region`, in document `doc`.
pub struct RenameRegionSheet {
    doc: DocId,
    region: u64,
    message: String,
    name: Entity<TextInput>,
}

impl RenameRegionSheet {
    fn new(doc: DocId, region: u64, current: &str, cx: &mut App) -> Self {
        let name = cx.new(|cx| TextInput::new(LABEL, cx).with_text(current));
        RenameRegionSheet {
            doc,
            region,
            message: message(current),
            name,
        }
    }

    /// OK: the typed name, on the sheet's own document (a refusal is that
    /// document's status line).
    fn rename(&self, cx: &mut App) {
        let name = self.name.read(cx).text().to_owned();
        let (doc, region) = (self.doc, self.region);
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| {
                // The refusal is already in the status line.
                let _ = d.rename_region_block(region, &name);
            });
            cx.notify();
        });
    }
}

impl Sheet for RenameRegionSheet {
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

/// Region menu > Rename…: the sheet on `view`'s window for region
/// `region` named `current` (empty: unnamed), its field taking the
/// keyboard. None shows while another sheet is up, or under the control
/// channel.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    region: u64,
    current: &str,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if crate::control::channel_on(cx) || view.sheet_label().is_some() {
        return;
    }
    let sheet = RenameRegionSheet::new(view.doc(), region, current, cx);
    let field = sheet.name.focus_handle(cx);
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        window.focus(&field, cx);
    }
}
