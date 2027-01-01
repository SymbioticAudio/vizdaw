//! Save Preset, Rename Preset and Delete Preset (own presets): a dialog
//! window of its own for each, as a plug-in's own view would cover a sheet
//! in the plug-in window. [`PresetDialog`] decides what it says; the files
//! are written off the UI thread, and the dialog closes when they are. When
//! that fails it stays, with the reason and the name that was typed.
//!
//! A slot has one dialog at a time. It goes with its slot, its song, or
//! once the control channel is on ([`present`]).

use std::time::Duration;

use core_control::{ControlError, registry};
use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled, Task, Window, WindowHandle,
    div, px, rgb,
};
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::mixer::MixerModel;
use vizdaw_app::presets::{
    self, DELETE_IT, PRESET_FAILED, PresetDialog, PresetsOf, REPLACE, STILL_LOADING,
};
use vizdaw_app::{DocId, DocumentModel};
use vizdaw_ffi::PresetDone;
use vizdaw_ffi::snapshot::{PluginFormatTag, SlotRow};

use super::for_daw::{reason_row, waiting_row, warning_row};
use crate::app_state::AppState;
use crate::plugin_windows::PresetAsk;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton, SheetDialog};
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The name field's label.
const NAME: &str = "Name";
const CANCEL: &str = "Cancel";
/// Work that takes longer says so.
const SLOW: Duration = Duration::from_millis(500);

/// The state of one dialog, which its window and its work share.
struct Asking {
    doc: DocId,
    slot: u64,
    dialog: PresetDialog,
    /// None: a question without a name.
    field: Option<Entity<TextInput>>,
    /// Why the last try failed, and the text it was with.
    failed: Option<(String, String)>,
    work: Option<Work>,
}

/// The files are being written.
struct Work {
    slow: bool,
    /// Sets `slow`; it goes with the work.
    _timer: Task<()>,
}

impl Asking {
    fn text(&self, cx: &App) -> String {
        let field = self.field.as_ref();
        field.map_or_else(String::new, |f| f.read(cx).text().to_owned())
    }
}

/// An open dialog.
#[derive(Clone)]
struct Open {
    doc: DocId,
    slot: u64,
    ask: PresetAsk,
    /// The plug-in it is for: the slot may get another.
    plugin: (PluginFormatTag, String),
    /// The song and its slots when it was looked at last ([`versions`]).
    seen: (u64, u64),
    window: WindowHandle<SheetDialog>,
    asking: Entity<Asking>,
}

#[derive(Default)]
struct Dialogs(Vec<Open>);

impl Global for Dialogs {}

/// What moves when a slot of `d` may have gone or changed.
fn versions(d: &DocumentModel) -> (u64, u64) {
    (d.snapshot().version, d.slots_version())
}

/// What slot `slot` of `d` holds: `Ok(None)` when it is gone, an error when
/// that cannot be read now.
fn slot_row(d: &DocumentModel, slot: u64) -> Result<Option<SlotRow>, vizdaw_ffi::VizError> {
    let mixer = d.session().mixer()?;
    let mut all = mixer.strips.iter().flat_map(MixerModel::slots);
    Ok(all.find(|s| s.id == slot).cloned())
}

/// The refusal of `command` without what its dialog asks for.
pub(crate) fn needs(command: &str) -> ControlError {
    let dialogs = registry::find(command).map_or(&[][..], |c| c.dialogs);
    match dialogs.first() {
        Some(d) => ControlError::dialog(d.name, d.answered_by),
        None => ControlError::dialog(command, &[]),
    }
}

/// Opens the dialog for `ask` on slot `slot` of `doc`, or brings it to the
/// front; another one the slot has goes, unless it is writing. Under the
/// control channel none opens, and the status line says so. Call it outside
/// any window's update.
pub(crate) fn open(doc: DocId, slot: u64, ask: PresetAsk, cx: &mut App) {
    let app = AppState::global(cx);
    let store = &app.read(cx).store;
    let Some(d) = store.document(doc) else {
        return;
    };
    let seen = versions(d);
    let read = d.session().plugin_presets(slot);
    let read = read.and_then(|row| Ok((row, slot_row(d, slot)?)));
    let (row, held) = match read {
        Ok((row, Some(held))) if row.offered => (row, held),
        // Gone since the click.
        Ok(_) => return,
        Err(e) => return say(doc, vizdaw_app::alerts::error_message(&e), cx),
    };
    let of = PresetsOf::new(&held.plugin.name, &row);
    let dialog = match ask.clone() {
        PresetAsk::Save => PresetDialog::Save { of },
        PresetAsk::Rename(preset) => PresetDialog::Rename { of, preset },
        PresetAsk::Delete(preset) => PresetDialog::Delete { of, preset },
    };
    if crate::control::channel_on(cx) {
        return say(doc, needs(dialog.command()).message, cx);
    }
    let windows = cx.windows();
    let all = &mut cx.default_global::<Dialogs>().0;
    all.retain(|o| windows.contains(&o.window.into()));
    let there = all.iter().find(|o| (o.doc, o.slot) == (doc, slot)).cloned();
    if let Some(there) = there {
        if there.ask == ask || there.asking.read(cx).work.is_some() {
            there
                .window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
            return;
        }
        close(&there, cx);
    }
    let field = dialog
        .first_text()
        .map(|t| cx.new(|cx| TextInput::new("", cx).with_text(t).compact()));
    let focus = field.as_ref().map(|f| f.focus_handle(cx));
    let title = dialog.title();
    // Two plug-in windows may each have one.
    let of = {
        let windows = &AppState::global(cx).read(cx).plugin_windows;
        windows.plugin_model(doc, slot).map(|m| m.title())
    };
    let of = of.unwrap_or_else(|| held.plugin.name.clone());
    let asking = cx.new(|_| Asking {
        doc,
        slot,
        dialog,
        field,
        failed: None,
        work: None,
    });
    let sheet = PresetSheet {
        asking: asking.clone(),
        title,
        label: format!("{title} \u{2014} {of}"),
    };
    let Some(window) = SheetDialog::open(Box::new(sheet), cx) else {
        return say(doc, "The dialog could not be opened.".into(), cx);
    };
    if let Some(focus) = focus {
        window
            .update(cx, |_, window, cx| window.focus(&focus, cx))
            .ok();
    }
    cx.default_global::<Dialogs>().0.push(Open {
        doc,
        slot,
        ask,
        plugin: (held.plugin.format, held.plugin.id),
        seen,
        window,
        asking: asking.clone(),
    });
    // The list may be old, or not read yet when a key asked.
    crate::plugin_windows::list_presets(doc, slot, cx, move |cx| {
        let Some(row) = listed(doc, slot, cx) else {
            return;
        };
        let text = asking.read(cx).text(cx);
        asking.update(cx, |a, _| a.dialog.listed(&text, row));
        notify(cx);
    });
}

/// The user's presets for slot `slot` as the core has them now.
fn listed(doc: DocId, slot: u64, cx: &App) -> Option<Vec<vizdaw_ffi::OwnPresetRow>> {
    let d = AppState::global(cx).read(cx).store.document(doc)?;
    let row = d.session().plugin_presets(slot).ok()?;
    row.offered.then_some(row.yours)
}

/// The dialogs draw again when the app's state says so.
fn notify(cx: &mut App) {
    AppState::global(cx).update(cx, |_, cx| cx.notify());
}

fn say(doc: DocId, message: String, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        s.store
            .with_document(doc, |d, _| d.set_status(Some(message)));
        cx.notify();
    });
}

fn close(o: &Open, cx: &mut App) {
    o.window
        .update(cx, |_, window, _| window.remove_window())
        .ok();
    let window = o.window;
    cx.default_global::<Dialogs>()
        .0
        .retain(|o| o.window != window);
}

/// Closes the dialogs whose song, slot or plug-in is gone, and all of them
/// once the control channel is on. Call it outside any update.
pub(crate) fn present(cx: &mut App) {
    let all = match cx.try_global::<Dialogs>() {
        Some(d) if !d.0.is_empty() => d.0.clone(),
        _ => return,
    };
    let channel = crate::control::channel_on(cx);
    let windows = cx.windows();
    for o in all {
        let d = AppState::global(cx).read(cx).store.document(o.doc);
        let now = d.map(versions);
        let held = d.filter(|_| now != Some(o.seen));
        let held = held.map(|d| slot_row(d, o.slot));
        let gone = match &held {
            Some(Ok(held)) => held
                .as_ref()
                .is_none_or(|s| (s.plugin.format, &s.plugin.id) != (o.plugin.0, &o.plugin.1)),
            _ => now.is_none(),
        };
        if channel || gone || !windows.contains(&o.window.into()) {
            close(&o, cx);
        } else if let (Some(now), Some(Ok(_))) = (now, held) {
            // One that cannot be read now is looked at again next time.
            let all = &mut cx.default_global::<Dialogs>().0;
            for open in all.iter_mut().filter(|x| x.window == o.window) {
                open.seen = now;
            }
        }
    }
}

/// The button: what the dialog asks is done, with the text that is in the
/// field now. A refusal shows in the dialog.
fn go(asking: &Entity<Asking>, cx: &mut App) {
    let a = asking.read(cx);
    let (doc, slot, text) = (a.doc, a.slot, a.text(cx));
    let (dialog, working) = (a.dialog.clone(), a.work.is_some());
    if working || !dialog.check(&text).can_save {
        return;
    }
    let app = AppState::global(cx);
    let loading = app.read(cx).plugin_windows.is_preset_loading(doc, slot);
    let begun = app.update(cx, |s, cx| {
        cx.notify();
        s.store.with_document(doc, |d, _| {
            if loading {
                return Err(STILL_LOADING.to_owned());
            }
            d.set_status(None);
            dialog.begin(&text, d, slot).map_err(|e| e.message)
        })
    });
    let work = match begun {
        Some(Ok(work)) => work,
        Some(Err(why)) => {
            asking.update(cx, |a, _| a.failed = Some((text, why)));
            return;
        }
        // The song is gone, and the dialog goes too.
        None => return,
    };
    let slow = asking.downgrade();
    let timer = cx.spawn(async move |cx| {
        cx.background_executor().timer(SLOW).await;
        cx.update(|cx| {
            slow.update(cx, |a, _| {
                if let Some(w) = &mut a.work {
                    w.slow = true;
                }
            })
            .ok();
            notify(cx);
        });
    });
    asking.update(cx, |a, _| {
        a.failed = None;
        a.work = Some(Work {
            slow: false,
            _timer: timer,
        });
    });
    let wait = crate::plugin_windows::preset_delay(cx).map(|d| cx.background_executor().timer(d));
    let written = cx.background_executor().spawn(async move {
        if let Some(wait) = wait {
            wait.await;
        }
        work.run()
    });
    let asking = asking.clone();
    cx.spawn(async move |cx| {
        let done = written.await;
        cx.update(|cx| landed(&asking, text, done, cx));
    })
    .detach();
}

/// The files are written, or were not: the dialog closes, or says why and
/// can be tried again. Without its window or its song an error is an alert.
fn landed(asking: &Entity<Asking>, text: String, done: PresetDone, cx: &mut App) {
    let a = asking.read(cx);
    let (doc, slot, command) = (a.doc, a.slot, a.dialog.command());
    let windows = cx.windows();
    let open = cx.default_global::<Dialogs>().0.iter();
    let open = open
        .filter(|o| windows.contains(&o.window.into()))
        .find(|o| o.asking == *asking)
        .cloned();
    let (asks_again, failure) = (done.asks_again(), done.failure());
    let written = failure.is_none();
    let (song, failed) = AppState::global(cx).update(cx, |s, cx| {
        let result = s
            .store
            .with_document(doc, |d, _| presets::finish(command, done, d));
        s.plugin_windows.read_presets(doc, &s.store);
        cx.notify();
        match result {
            Some(r) => (true, r.err().map(|e| e.message)),
            None => (
                false,
                failure.map(|e| vizdaw_app::alerts::error_message(&e)),
            ),
        }
    });
    // Without its song the dialog goes too ([`present`]).
    match (open.filter(|_| song), failed) {
        (Some(open), None) => close(&open, cx),
        (Some(_), Some(why)) => {
            let yours = listed(doc, slot, cx);
            asking.update(cx, |a, _| {
                a.work = None;
                let told = a.dialog.check(&text).note.is_some();
                match yours {
                    Some(yours) if asks_again => a.dialog.refused(yours),
                    Some(yours) => a.dialog.failed(&text, yours),
                    None => {}
                }
                // A name that was taken meanwhile is now the dialog's own
                // question.
                let asks = !told && a.dialog.check(&text).note.is_some();
                a.failed = (!asks).then_some((text, why));
            });
        }
        (None, Some(why)) => {
            let why = asking.read(cx).dialog.alert(&text, written, &why);
            AppState::global(cx).update(cx, |s, cx| {
                let alert = AlertItem::new(PRESET_FAILED, why);
                s.store.post_document_alert(doc, alert);
                cx.notify();
            })
        }
        (None, None) => {}
    }
}

/// A dialog as a [`Sheet`].
struct PresetSheet {
    asking: Entity<Asking>,
    title: &'static str,
    /// The title with the track and plug-in, as their window has them.
    label: String,
}

impl Sheet for PresetSheet {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn question(&self, cx: &App) -> String {
        let a = self.asking.read(cx);
        a.dialog.question(&a.text(cx))
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let a = self.asking.read(cx);
        let text = a.text(cx);
        let state = a.dialog.check(&text);
        let field = a.field.clone();
        let question = matches!(a.dialog, PresetDialog::Delete { .. });
        let working = (a.work.as_ref())
            .filter(|w| w.slow)
            .map(|_| a.dialog.working());
        // A reason is about the name it was given for.
        let failed = a.failed.as_ref().filter(|(t, _)| *t == text);
        let failed = failed.map(|(_, why)| why.clone());
        let mut body = div().flex_1().min_h_0().flex().flex_col().gap_3().child(
            div()
                .relative()
                .flex_none()
                .font_weight(gpui::FontWeight::BOLD)
                .child(self.title)
                .child(scope.control("text", self.title, true)),
        );
        if let Some(field) = field {
            let focused = field.focus_handle(cx).is_focused(window);
            let record = scope.control_with("textfield", NAME, true, Some(&text), focused);
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(colors::text()))
                            .child(NAME),
                    )
                    .child(
                        // An edge: in one theme the field has the window's colour.
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .border_1()
                            .border_color(rgb(colors::dim()))
                            .child(field)
                            .child(record),
                    ),
            );
        }
        let mut lines = div()
            .id("preset-dialog-lines")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        if let Some(why) = failed {
            lines = lines.child(reason_row(&why, scope));
        }
        if let Some(note) = state.note {
            lines = lines.child(if question {
                div()
                    .relative()
                    .w_full()
                    .min_h(px(0.))
                    .flex_none()
                    .child(note.clone())
                    .child(scope.control("text", &note, true))
                    .into_any_element()
            } else {
                warning_row(&note, scope)
            });
        }
        if let Some(working) = working {
            lines = lines.child(waiting_row(working, scope));
        }
        body.child(lines).into_any_element()
    }

    fn buttons(&self, cx: &App) -> Vec<SheetButton> {
        let a = self.asking.read(cx);
        let state = a.dialog.check(&a.text(cx));
        let asks = state.button == REPLACE || state.button == DELETE_IT;
        let (cancel, other) = match asks {
            true => (ButtonRole::DefaultCancel, ButtonRole::Destructive),
            false => (ButtonRole::Cancel, ButtonRole::Default),
        };
        let cancel = SheetButton::new(CANCEL, cancel);
        let other = SheetButton::new(state.button, other);
        if a.work.is_some() {
            // What is being written cannot be stopped.
            return vec![cancel.disabled(), other.disabled()];
        }
        let other = if state.can_save {
            other
        } else {
            other.disabled()
        };
        vec![cancel, other]
    }

    /// Room for a reason and a note of two lines each.
    fn dialog_size(&self, _: &App) -> (f32, f32) {
        (480., 250.)
    }

    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        let field = self.asking.read(cx).field.as_ref();
        field.map(|f| f.focus_handle(cx)).into_iter().collect()
    }

    fn press(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool {
        if index == 0 {
            return true;
        }
        // The click took the keyboard from the name, which may have to change.
        if let Some(field) = self.focus_order(cx).first() {
            window.focus(field, cx);
        }
        go(&self.asking, cx);
        false
    }
}
