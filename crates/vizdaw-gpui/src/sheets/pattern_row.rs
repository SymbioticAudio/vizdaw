//! The Step Editor's three questions about a row (step sequencer plan Task
//! 11): Rename Row, Change Note and Hit Length, each a sheet with one
//! field, as Rename Region's. OK changes the row the sheet opened on, in
//! its own document, as one undo step; what is no note, or no number from
//! 1 to 100, is an alert and changes nothing. Under the control channel no
//! sheet shows; the commands take `name`, `note` and `percent`.

use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, IntoElement, ParentElement,
    Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::step_editor::RowChange;

use crate::app_state::AppState;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

const CANCEL: &str = "Cancel";
const BAD_NOTE: &str = "Type one note, such as C2 or 36.";
const BAD_LENGTH: &str = "Type a whole number from 1 to 100.";

/// What a sheet asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Name,
    Note,
    HitLength,
}

impl Ask {
    /// The question of the command that needs the dialog `title`.
    pub fn of(title: Option<&str>) -> Option<Ask> {
        [Ask::Name, Ask::Note, Ask::HitLength]
            .into_iter()
            .find(|a| Some(a.title()) == title)
    }

    pub fn title(self) -> &'static str {
        match self {
            Ask::Name => "Rename Row",
            Ask::Note => "Change Note",
            Ask::HitLength => "Hit Length",
        }
    }

    /// The field's label.
    pub fn label(self) -> &'static str {
        match self {
            Ask::Name => "Row name",
            Ask::Note => "Note",
            Ask::HitLength => "Percent of a step",
        }
    }

    fn message(self, row: &str) -> String {
        match self {
            Ask::Name => format!("A new name for \u{201C}{row}\u{201D}:"),
            Ask::Note => format!("The note \u{201C}{row}\u{201D} plays, by name or number:"),
            Ask::HitLength => format!("How long the hits of \u{201C}{row}\u{201D} last:"),
        }
    }

    fn ok(self) -> &'static str {
        match self {
            Ask::Name => "Rename",
            Ask::Note | Ask::HitLength => "Change",
        }
    }

    /// What `text` changes, or what is wrong with it.
    fn change(self, text: &str) -> Result<RowChange, &'static str> {
        let text = text.trim();
        let mut change = RowChange::default();
        match self {
            Ask::Name => change.name = Some(text.to_owned()),
            Ask::Note => {
                let notes = vizdaw_ffi::step_parse_pitches(text.to_owned());
                match notes.as_deref() {
                    Ok([note]) => change.note = Some(*note),
                    _ => return Err(BAD_NOTE),
                }
            }
            Ask::HitLength => {
                let number = text.trim_end_matches('%').trim_end().parse();
                match number {
                    Ok(percent @ 1..=100) => change.hit_len = Some(percent),
                    _ => return Err(BAD_LENGTH),
                }
            }
        }
        Ok(change)
    }
}

/// The sheet of row `row` of pattern `region`, in document `doc`.
pub struct PatternRowSheet {
    ask: Ask,
    doc: DocId,
    region: u64,
    row: u64,
    message: String,
    field: Entity<TextInput>,
}

impl PatternRowSheet {
    /// OK: the typed text, read now, on the sheet's own document and row.
    fn change(&self, cx: &mut App) {
        let text = self.field.read(cx).text().to_owned();
        let (ask, doc, region, row) = (self.ask, self.doc, self.region, self.row);
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| match ask.change(&text) {
                Err(wrong) => d.alert = Some(AlertItem::new(ask.title(), wrong)),
                // A refusal is in the status line, and said here.
                Ok(change) => {
                    if !d.change_step_row(region, row, change)
                        && let Some(why) = d.status().map(str::to_owned)
                    {
                        d.alert = Some(AlertItem::new(ask.title(), why));
                    }
                }
            });
            cx.notify();
        });
    }
}

impl Sheet for PatternRowSheet {
    fn label(&self) -> String {
        self.ask.title().to_owned()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let text = self.field.read(cx).text().to_owned();
        let focused = self.field.focus_handle(cx).is_focused(window);
        let (title, label) = (self.ask.title(), self.ask.label());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .relative()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(title)
                    .child(scope.control("text", title, true)),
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
                            .child(label),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(200.))
                            .child(self.field.clone())
                            .child(scope.control_with(
                                "textfield",
                                label,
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
            SheetButton::new(self.ask.ok(), ButtonRole::Default),
        ]
    }

    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        vec![self.field.focus_handle(cx)]
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 1 {
            self.change(cx);
        }
        true
    }
}

/// Asks `ask` of the row selected in the Step Editor used last, the field
/// holding what it is now and taking the keyboard. None shows while
/// another sheet is up, or under the control channel.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    ask: Ask,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if crate::control::channel_on(cx) || view.sheet_label().is_some() {
        return;
    }
    let asked = view.read_model(cx, |d| {
        let (region, row, note) = d.selected_step_row()?;
        let now = match ask {
            Ask::Name => row.name.clone(),
            Ask::Note => note,
            Ask::HitLength => row.hit_len.to_string(),
        };
        Some((region, row.id, ask.message(&row.name), now))
    });
    let Some((region, row, message, now)) = asked.flatten() else {
        return;
    };
    let field = cx.new(|cx| TextInput::new(ask.label(), cx).with_text(&now));
    let focus = field.focus_handle(cx);
    let sheet = PatternRowSheet {
        ask,
        doc: view.doc(),
        region,
        row,
        message,
        field,
    };
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        window.focus(&focus, cx);
    }
}
