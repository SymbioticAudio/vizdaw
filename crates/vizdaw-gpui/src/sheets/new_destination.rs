//! The New MIDI Destination sheet (slice 10i Task 5; Swift
//! `NewMIDIDestinationSheet`, `S/SynthSheetViews.swift:83-124`): a name,
//! the MIDI port, the channel 1 to 16, Cancel and Add. The ports are read
//! off the UI thread and the sheet shows when the read lands, if its
//! window is still open and no other sheet is up (Ruling 5). Under the
//! control channel nothing shows and nothing is read (Ruling 3). Add runs
//! on the sheet's own document and is off until the draft can be added.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, deferred, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::destination_sheets::{
    NEW_DESTINATION_ON_CHANNEL, NewDestinationDraft, begin_new_destination, can_add,
    commit_new_destination,
};
use vizdaw_app::lane_inputs::empty_ports;
use vizdaw_app::take_commands::take_track;

use super::audio_format::row;
use crate::app_state::AppState;
use crate::controls::stepper::{Range, stepper_buttons};
use crate::popup_list::{popup_anchor, popup_list};
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::strip_palette::tokens;
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The sheet's title (`S/SynthSheetViews.swift:92`).
pub const TITLE: &str = "New MIDI Destination";
/// The name field's label (`:95`).
pub const NAME: &str = "Name";
/// The port picker's label (`:97`).
pub const PORT: &str = "MIDI port";
/// What the sheet says with no port (`:101`).
pub const NO_PORT: &str = "No MIDI destination is connected.";
const CHANNEL: &str = "Channel";
const WIDTH: f32 = 440.;

/// A line of text, in the tree as a `text`.
pub(crate) fn line(t: &str, scope: &mut RegistryScope) -> gpui::Div {
    div()
        .relative()
        .text_color(rgb(colors::text()))
        .child(t.to_owned())
        .child(scope.control("text", t, true))
}

/// A message under the fields, in the error colour when `error`.
pub(crate) fn message_line(t: &str, error: bool, scope: &mut RegistryScope) -> gpui::Div {
    let c = if error {
        tokens().state_error
    } else {
        colors::text()
    };
    line(t, scope).text_color(rgb(c))
}

/// The system's MIDI destinations, as a sheet reads them.
pub(crate) struct DestinationPorts {
    /// Their full names.
    pub names: Vec<String>,
    /// The short names that mean one of them, each with its full name.
    pub short: HashMap<String, String>,
}

/// Reads the MIDI destination ports on the background executor, then
/// runs `then` on `view` with them, in the window that asked. A window
/// that closed meanwhile, or one already showing a sheet, drops the read
/// (Ruling 5).
pub(crate) fn read_ports_then(
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
    then: impl FnOnce(
        &mut crate::shell::DocumentWindow,
        DestinationPorts,
        &mut Window,
        &mut gpui::Context<crate::shell::DocumentWindow>,
    ) + 'static,
) {
    let core = AppState::global(cx).read(cx).store.core();
    cx.spawn_in(window, async move |this, cx| {
        let ports = cx
            .background_executor()
            .spawn(async move {
                DestinationPorts {
                    names: core.midi_destination_ports(),
                    short: core.midi_destination_short_names(),
                }
            })
            .await;
        this.update_in(cx, |view, window, cx| {
            if view.sheet_label().is_none() {
                then(view, ports, window, cx);
            }
        })
        .ok();
    })
    .detach();
}

/// What a pick does, given the item's index.
pub(crate) type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// What a picker shows: its slot among the sheet's pickers, its label,
/// the chosen title and every item's title.
pub(crate) struct Choice<'a> {
    pub which: usize,
    pub label: &'a str,
    pub chosen: &'a str,
    pub titles: &'a [String],
}

/// A picker: its face (`menu` labelled `label`, its value the choice) and,
/// while `which` is the open one, its items (`menuitem`s). A pick calls
/// `on_pick` with the item's index. One picker is open per sheet.
pub(crate) fn picker(
    pick: Choice<'_>,
    open: &Entity<Option<usize>>,
    scope: &mut RegistryScope,
    on_pick: OnPick,
    cx: &App,
) -> AnyElement {
    let Choice {
        which,
        label,
        chosen,
        titles,
    } = pick;
    let is_open = *open.read(cx) == Some(which);
    let toggle = open.clone();
    let face = div()
        .id(("destination-picker", which))
        .relative()
        .h(px(24.))
        .min_w(px(120.))
        .px_2()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .border_1()
        .border_color(colors::border())
        .bg(rgb(colors::button()))
        .text_color(rgb(colors::text()))
        .child(chosen.to_owned())
        .child(div().text_color(rgb(colors::dim())).child("\u{25BE}"))
        .child(scope.control_with("menu", label, true, Some(chosen), false))
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            toggle.update(cx, |o, _| *o = (*o != Some(which)).then_some(which));
            window.refresh();
        });
    face.when(is_open, |d| {
        let frame = div()
            .id("destination-list")
            .flex()
            .flex_col()
            .min_w(px(120.))
            .py_1()
            .bg(rgb(colors::list()))
            .border_1()
            .border_color(colors::border());
        let mut list = popup_list(frame, scope).key(("destination-list", which));
        for (i, title) in titles.iter().enumerate() {
            let (open, on_pick) = (open.clone(), on_pick.clone());
            let item = div()
                .id(("destination-item", i))
                .relative()
                .px_3()
                .py_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(colors::button())))
                .child(title.clone())
                .child(scope.control_selected("menuitem", title, true, None, title == chosen))
                .on_click(move |_, window, cx| {
                    open.update(cx, |o, _| *o = None);
                    on_pick(i, window, cx);
                    window.refresh();
                    cx.stop_propagation();
                });
            list = list.row(item, title == chosen);
        }
        d.child(
            div()
                .absolute()
                .top_full()
                .left_0()
                .child(deferred(popup_anchor().child(list)).with_priority(3)),
        )
    })
    .into_any_element()
}

/// What the sheet holds besides its name field.
struct NewState {
    draft: NewDestinationDraft,
    message: Option<String>,
    open: Entity<Option<usize>>,
}

/// The New MIDI Destination sheet of document `doc`.
pub struct NewDestinationSheet {
    doc: DocId,
    state: Entity<NewState>,
    name: Entity<TextInput>,
}

impl NewDestinationSheet {
    /// The draft with the typed name.
    fn current(&self, cx: &App) -> NewDestinationDraft {
        let mut d = self.state.read(cx).draft.clone();
        d.name = self.name.read(cx).text().to_owned();
        d
    }
}

impl Sheet for NewDestinationSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let d = self.current(cx);
        let (message, open) = {
            let s = self.state.read(cx);
            (s.message.clone(), s.open.clone())
        };
        let focused = self.name.focus_handle(cx).is_focused(window);
        let name = div()
            .relative()
            .w(px(240.))
            .child(self.name.clone())
            .child(scope.control_with("textfield", NAME, true, Some(&d.name), focused));
        let port: AnyElement = if d.ports.is_empty() {
            // Windows: no MIDI there yet, said instead.
            let no_midi = AppState::global(cx)
                .read(cx)
                .store
                .core()
                .midi_unavailable();
            line(&empty_ports(NO_PORT, no_midi.as_deref()), scope).into_any_element()
        } else {
            let st = self.state.clone();
            let ports = d.ports.clone();
            let pick_from = ports.clone();
            picker(
                Choice {
                    which: 0,
                    label: PORT,
                    chosen: &d.port,
                    titles: &ports,
                },
                &open,
                scope,
                Rc::new(move |i, _, cx| {
                    if let Some(p) = pick_from.get(i) {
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
        let st = self.state.clone();
        let channel = stepper_buttons(
            CHANNEL,
            Range {
                min: 1,
                max: 16,
                step: 1,
            },
            i64::from(d.channel),
            scope,
            move |v, window, cx| {
                st.update(cx, |s, cx| {
                    s.draft.channel = v as u8;
                    cx.notify();
                });
                window.refresh();
            },
        );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(line(TITLE, scope).font_weight(gpui::FontWeight::BOLD))
            .child(row(NAME, name))
            .child(row(PORT, port))
            .child(row(
                CHANNEL,
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(line(&format!("{CHANNEL} {}", d.channel), scope))
                    .child(channel),
            ))
            .when_some(message, |el, m| el.child(message_line(&m, true, scope)))
            .into_any_element()
    }

    fn buttons(&self, cx: &App) -> Vec<SheetButton> {
        let add = SheetButton::new("Add", ButtonRole::Default);
        vec![
            SheetButton::new("Cancel", ButtonRole::Cancel),
            if can_add(&self.current(cx)) {
                add
            } else {
                add.disabled()
            },
        ]
    }

    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        vec![self.name.focus_handle(cx)]
    }

    fn press(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool {
        if index == 0 {
            return true;
        }
        let draft = self.current(cx);
        let doc = self.doc;
        let result = AppState::global(cx).update(cx, |s, cx| {
            cx.notify();
            s.store
                .with_document(doc, |d, _| commit_new_destination(d, &draft))
        });
        let closes = matches!(result, Some(Ok(())));
        if !closes {
            let m = match result {
                Some(Err(e)) => e,
                _ => "This document is closed.".into(),
            };
            self.state.update(cx, |s, cx| {
                s.message = Some(m);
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

/// New MIDI Destination… on track `lane` of sequence `seq`: reads the
/// ports in the background, then shows the sheet over `view`'s window.
/// Under the control channel it shows nothing, reads nothing and sets the
/// status line.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    seq: u64,
    lane: u64,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if view.sheet_label().is_some() {
        return;
    }
    if crate::control::channel_on(cx) {
        view.with_model(cx, |d| {
            d.set_status(Some(NEW_DESTINATION_ON_CHANNEL.into()))
        });
        return;
    }
    read_ports_then(window, cx, move |view, ports, window, cx| {
        let draft = view
            .with_model(cx, |d| {
                let row = take_track(d, seq, lane)?;
                begin_new_destination(d, seq, &row, ports.names, false)
            })
            .flatten();
        let Some(draft) = draft else { return };
        let name = cx.new(|cx| TextInput::new(NAME, cx).with_text(&draft.name));
        let open = cx.new(|_| None);
        let state = cx.new(|_| NewState {
            draft,
            message: None,
            open,
        });
        let field = name.focus_handle(cx);
        let sheet = NewDestinationSheet {
            doc: view.doc(),
            state: state.clone(),
            name,
        };
        if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
            window.focus(&field, cx);
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
        }
    });
}
