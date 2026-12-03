//! The destination editor (slice 10i Task 5; Swift `EditDestinationSheet`,
//! `S/SynthSheetViews.swift:129-193`): an external MIDI destination's
//! name, port, channel and return latency, with Measure. Cancel and Done;
//! Return is Done (Ruling 7): it commits and closes, and a refused value
//! keeps the sheet with its message. The ports are read off the UI thread
//! and the sheet shows when the read lands (Ruling 5); under the control
//! channel nothing shows and nothing is read (Ruling 3). The sheet reads
//! the session when it opens, at Done, and when a Measure of its
//! destination lands (Ruling 6).

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::destination_sheets::{
    EDIT_DESTINATION_ON_CHANNEL, EditDestinationDraft, MEASURING, begin_edit_destination,
    commit_edit, measured,
};

use super::audio_format::row;
use super::new_destination::{Choice, line, message_line, picker, read_ports_then};
use super::track_synth::MEASURE_HELP;
use crate::app_state::AppState;
use crate::measure;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

const NAME_PLACEHOLDER: &str = "Name";
const NAME_LABEL: &str = "Destination name";
const PORT: &str = "MIDI port";
const CHANNEL: &str = "MIDI channel";
const LATENCY: &str = "Return latency (ms)";
const WIDTH: f32 = 440.;

/// What the sheet holds besides its fields' text.
struct EditState {
    draft: EditDestinationDraft,
    name: Entity<TextInput>,
    latency: Entity<TextInput>,
    /// The line under the fields, and whether it is a refusal.
    message: Option<(String, bool)>,
    open: Entity<Option<usize>>,
}

/// The destination editor of document `doc`.
pub struct EditDestinationSheet {
    doc: DocId,
    title: String,
    state: Entity<EditState>,
}

impl EditDestinationSheet {
    /// The draft with the typed name and latency.
    fn current(&self, cx: &App) -> EditDestinationDraft {
        let s = self.state.read(cx);
        let mut d = s.draft.clone();
        d.name = s.name.read(cx).text().to_owned();
        d.latency_text = s.latency.read(cx).text().to_owned();
        d
    }
}

/// Measure: one at a time per document, off the UI thread, through
/// `measure::spawn`, which applies the step once whether or not the sheet
/// is still up. The result reaches every open editor on the destination
/// ([`hear_measures`]).
fn start_measure(doc: DocId, state: &Entity<EditState>, cx: &mut App) {
    if measure::running(doc, cx) {
        return;
    }
    let dest = state.read(cx).draft.dest;
    measure::spawn(doc, dest, cx, |_, _| {});
}

/// What a Measure of the editor's destination finds fills its latency
/// field, whoever started it, so Done never writes an older value back
/// (`M/SynthSheets.swift:177-187`).
fn hear_measures(doc: DocId, state: &Entity<EditState>, cx: &mut App) {
    let weak = state.downgrade();
    measure::on_landed(
        doc,
        state.downgrade().into(),
        move |dest, r, cx| {
            let Some(state) = weak.upgrade() else { return };
            if state.read(cx).draft.dest != dest {
                return;
            }
            let (text, field) = state.update(cx, |s, cx| {
                let m = measured(Some(&mut s.draft), dest, r);
                s.message = Some((m, r.is_err()));
                cx.notify();
                (s.draft.latency_text.clone(), s.latency.clone())
            });
            if r.is_ok() {
                field.update(cx, |t, cx| t.set_text(&text, cx));
            }
        },
        cx,
    );
}

impl Sheet for EditDestinationSheet {
    fn label(&self) -> String {
        self.title.clone()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let d = self.current(cx);
        let measuring = measure::running(self.doc, cx);
        let (name, latency, message, open) = {
            let s = self.state.read(cx);
            let message = if measuring {
                Some((MEASURING.to_owned(), false))
            } else {
                s.message.clone()
            };
            (s.name.clone(), s.latency.clone(), message, s.open.clone())
        };
        let field =
            |label: &str, input: &Entity<TextInput>, text: &str, scope: &mut RegistryScope| {
                let focused = input.focus_handle(cx).is_focused(window);
                div()
                    .relative()
                    .w(px(240.))
                    .child(input.clone())
                    .child(scope.control_with("textfield", label, true, Some(text), focused))
            };
        let name_field = field(NAME_LABEL, &name, &d.name, scope);
        let latency_field = field(LATENCY, &latency, &d.latency_text, scope);

        let choices = d.port_choices();
        let titles: Vec<String> = choices.iter().map(|p| d.port_title(p)).collect();
        let port = {
            let st = self.state.clone();
            let from = choices.clone();
            picker(
                Choice {
                    which: 0,
                    label: PORT,
                    chosen: &d.port_title(&d.port),
                    titles: &titles,
                },
                &open,
                scope,
                Rc::new(move |i, _, cx| {
                    if let Some(p) = from.get(i) {
                        let p = p.clone();
                        st.update(cx, |s, cx| {
                            s.draft.port = p;
                            cx.notify();
                        });
                    }
                }),
                cx,
            )
        };
        let channels: Vec<String> = (1..=16).map(|n: u8| n.to_string()).collect();
        let channel = {
            let st = self.state.clone();
            picker(
                Choice {
                    which: 1,
                    label: CHANNEL,
                    chosen: &d.channel.to_string(),
                    titles: &channels,
                },
                &open,
                scope,
                Rc::new(move |i, _, cx| {
                    st.update(cx, |s, cx| {
                        s.draft.channel = i as u8 + 1;
                        cx.notify();
                    });
                }),
                cx,
            )
        };

        let doc = self.doc;
        let state = self.state.clone();
        let measure_button = {
            let mut face = div()
                .id("destination-measure")
                .px_3()
                .py_1()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(colors::disabled()))
                .text_color(rgb(if measuring {
                    colors::disabled()
                } else {
                    colors::text()
                }))
                .child("Measure");
            if !measuring {
                face = face.cursor_pointer().on_click(move |_, window, cx| {
                    start_measure(doc, &state, cx);
                    window.refresh();
                    cx.stop_propagation();
                });
            }
            div().relative().child(face).child(scope.control_with(
                "button",
                "Measure",
                !measuring,
                Some(MEASURE_HELP),
                false,
            ))
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(line(&self.title, scope).font_weight(gpui::FontWeight::BOLD))
            .child(row("Name", name_field))
            .child(row("MIDI port", port))
            .child(row("Channel", channel))
            .child(row(
                LATENCY,
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(latency_field)
                    .child(measure_button),
            ))
            .when_some(message, |el, (m, error)| {
                el.child(message_line(&m, error, scope))
            })
            .into_any_element()
    }

    fn buttons(&self, _: &App) -> Vec<SheetButton> {
        vec![
            SheetButton::new("Cancel", ButtonRole::Cancel),
            SheetButton::new("Done", ButtonRole::Default),
        ]
    }

    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        let s = self.state.read(cx);
        vec![s.name.focus_handle(cx), s.latency.focus_handle(cx)]
    }

    fn press(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool {
        if index == 0 {
            return true;
        }
        let draft = self.current(cx);
        let doc = self.doc;
        let result = AppState::global(cx).update(cx, |s, cx| {
            cx.notify();
            s.store.with_document(doc, |d, _| commit_edit(d, &draft))
        });
        let closes = matches!(result, Some(Ok(())));
        if !closes {
            let m = match result {
                Some(Err(e)) => e,
                _ => "This document is closed.".into(),
            };
            self.state.update(cx, |s, cx| {
                s.message = Some((m, true));
                cx.notify();
            });
        }
        window.refresh();
        closes
    }

    fn width(&self) -> f32 {
        WIDTH
    }
}

/// Edit Destination… on external destination `dest`: reads the ports in
/// the background, then shows the editor over `view`'s window. Under the
/// control channel it shows nothing, reads nothing and sets the status
/// line; a destination that is not external shows nothing.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    dest: u64,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if view.sheet_label().is_some() {
        return;
    }
    if crate::control::channel_on(cx) {
        view.with_model(cx, |d| {
            d.set_status(Some(EDIT_DESTINATION_ON_CHANNEL.into()))
        });
        return;
    }
    read_ports_then(window, cx, move |view, ports, window, cx| {
        let draft = view
            .with_model(cx, |d| begin_edit_destination(d, dest, ports.names, false))
            .flatten();
        let Some(mut draft) = draft else { return };
        draft.current_full = ports.short.get(&draft.current_port).cloned();
        let name = cx.new(|cx| TextInput::new(NAME_PLACEHOLDER, cx).with_text(&draft.name));
        let latency = cx.new(|cx| TextInput::new(LATENCY, cx).with_text(&draft.latency_text));
        let open = cx.new(|_| None);
        let title = draft.title.clone();
        let field = name.focus_handle(cx);
        let state = cx.new(|_| EditState {
            draft,
            name,
            latency,
            message: None,
            open,
        });
        hear_measures(view.doc(), &state, cx);
        let sheet = EditDestinationSheet {
            doc: view.doc(),
            title,
            state: state.clone(),
        };
        if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
            window.focus(&field, cx);
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
        }
    });
}
