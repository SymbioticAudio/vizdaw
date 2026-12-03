//! File › Import Stems Folder…: the folder panel (#21), the folder read off
//! the UI thread, then the sheet (480 wide), whose state and strings are the
//! store's ([`vizdaw_app::stems`]).
//!
//! `Song`; `Tempo`, what the MIDI says or a `BPM` field when it gives none;
//! `Bar 1` with `◀ beat`, the time in the audio and `beat ▶` (a dimmed
//! `start of the audio` with a typed tempo); a tick box per track, with what
//! it has; each problem and warning; `Cancel` and `Import`. The tracks and
//! the notes scroll, so the buttons stay in view.
//!
//! The import only ever makes a new project, so the sheet is no document's:
//! it shows on the front free document window, else in a dialog window of
//! its own ([`SheetDialog`]). Import opens the new project's window, whose
//! jobs banner has the progress and Cancel. Never under the control channel.

use crate::appearance::ThemedCorners as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    Subscription, Window, div, px, rgb,
};
use vizdaw_app::panels;
use vizdaw_app::stems::{
    AUDIO_START, BAR_1, BEAT_BACK, BEAT_ON, BPM, CANCEL, IMPORT, SONG, StemsSheet, TEMPO, TITLE,
    files_label,
};
use vizdaw_ffi::{StemTrackRow, StemsInfoRow};

use super::aaf::body_button;
use super::audio_format::{row, text, toggle};
use super::for_daw::error_row;
use crate::app_state::AppState;
use crate::file_panels::PanelPlace;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton, SheetDialog};
use crate::shell::DocumentWindow;
use crate::text_input::TextInput;
use crate::transport_bar::colors;

/// The card's width.
const WIDTH: f32 = 480.;
/// A track's row.
const TRACK_HEIGHT: f32 = 24.;
/// How tall the track list may grow before it scrolls, and how far a short
/// dialog may squeeze it.
const TRACKS_MAX_HEIGHT: f32 = 300.;
const TRACKS_MIN_HEIGHT: f32 = 2. * TRACK_HEIGHT;
/// How tall the problems and warnings may grow before they scroll.
const NOTES_MAX_HEIGHT: f32 = 120.;
/// For the dialog's size: a note's line, about how many characters fit on
/// one, and all that is neither a track nor a note.
const NOTE_LINE: f32 = 20.;
const NOTE_CHARS: usize = 60;
const REST_HEIGHT: f32 = 220.;

/// The Import Stems Folder sheet.
struct StemsImportSheet {
    /// The tempo field, for MIDI that gives none.
    tempo: Entity<TextInput>,
    /// What is typed is the sheet's tempo at once.
    _typed: Subscription,
}

impl StemsImportSheet {
    fn new(cx: &mut App) -> Self {
        let typed = sheet(cx).map_or_else(String::new, |a| a.tempo_text.clone());
        let tempo = cx.new(|cx| TextInput::new("", cx).compact().with_text(&typed));
        let _typed = cx.observe(&tempo, |field, cx| {
            let typed = field.read(cx).text().to_owned();
            if sheet(cx).is_some_and(|a| a.tempo_text != typed) {
                edit(cx, |a| a.tempo_text = typed);
            }
        });
        StemsImportSheet { tempo, _typed }
    }
}

/// The store's sheet.
fn sheet(cx: &App) -> Option<&StemsSheet> {
    AppState::global(cx).read(cx).store.stems()
}

fn edit(cx: &mut App, f: impl FnOnce(&mut StemsSheet)) {
    AppState::global(cx).update(cx, |s, cx| {
        s.store.edit_stems(f);
        cx.notify();
    });
}

/// One track: its tick box and what it has.
fn track_row(i: usize, t: &StemTrackRow, on: bool, scope: &mut RegistryScope) -> AnyElement {
    let name = t.name.clone();
    let tick = toggle(
        ("stems-track", i),
        &t.name,
        &t.name,
        on,
        true,
        scope,
        move |_, cx| edit(cx, |a| a.tick(&name, !on)),
    );
    let files = files_label(t);
    let mut row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(TRACK_HEIGHT))
        .child(div().flex_1().min_w_0().truncate().child(tick));
    if !files.is_empty() {
        let files = text(files, scope).flex_none().text_xs();
        row = row.child(files.text_color(rgb(colors::dim())));
    }
    row.into_any_element()
}

fn warning_row(w: &str, scope: &mut RegistryScope) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .gap_2()
        .child(
            div()
                .flex_none()
                .text_color(rgb(colors::warning()))
                .child("\u{26A0}"),
        )
        .child(text(w, scope).flex_1().min_w_0())
        .into_any_element()
}

fn problems(info: &StemsInfoRow) -> impl Iterator<Item = &String> {
    info.tracks.iter().filter_map(|t| t.problem.as_ref())
}

/// A column of `rows` in `scope`, `min` to `max` points tall, that scrolls.
/// The clip is on the box around the scrolling one, so it stays put.
fn scrolling(
    id: &'static str,
    (min, max): (f32, f32),
    rows: Vec<AnyElement>,
    scope: &RegistryScope,
) -> gpui::Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h(px(min))
        .max_h(px(max))
        .child(
            div()
                .id(id)
                .min_h_0()
                .overflow_y_scroll()
                .child(div().flex().flex_col().children(rows)),
        )
        .child(scope.clip())
}

impl Sheet for StemsImportSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn width(&self) -> f32 {
        WIDTH
    }

    /// As tall as what it shows; the lists take up what the estimate of the
    /// wrapped notes is out by.
    fn dialog_size(&self, cx: &App) -> (f32, f32) {
        let (mut tracks, mut notes) = (0, 0);
        if let Some(a) = sheet(cx) {
            let all = problems(a.info()).chain(&a.info().warnings);
            tracks = a.info().tracks.len();
            notes = all.map(|n| n.chars().count() / NOTE_CHARS + 1).sum();
        }
        let tracks = (tracks as f32 * TRACK_HEIGHT).clamp(TRACKS_MIN_HEIGHT, TRACKS_MAX_HEIGHT);
        let notes = (notes as f32 * NOTE_LINE).min(NOTES_MAX_HEIGHT);
        (WIDTH, REST_HEIGHT + tracks + notes)
    }

    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let Some(a) = sheet(cx).cloned() else {
            return div().into_any_element();
        };
        // A new read replaced what was typed.
        if self.tempo.read(cx).text() != a.tempo_text {
            self.tempo.update(cx, |t, cx| t.set_text(&a.tempo_text, cx));
        }
        let (tempo, bar) = if a.needs_tempo() {
            let focused = self.tempo.focus_handle(cx).is_focused(window);
            let typed = self.tempo.read(cx).text().to_owned();
            let field = div()
                .relative()
                .flex_none()
                .w(px(80.))
                .child(self.tempo.clone())
                .child(scope.control_with("textfield", TEMPO, true, Some(&typed), focused));
            (
                row(TEMPO, field).child(text(BPM, scope)),
                row(
                    BAR_1,
                    text(AUDIO_START, scope).text_color(rgb(colors::dim())),
                ),
            )
        } else {
            let mut beat = |id, title: &str, by| {
                body_button(id, title, title, None, scope, move |_, cx| {
                    edit(cx, |a| a.move_downbeat(by))
                })
            };
            let (back, on) = (beat(0, BEAT_BACK, -1), beat(1, BEAT_ON, 1));
            let label = a.tempo_label().unwrap_or_default();
            (
                row(TEMPO, text(&label, scope)),
                row(BAR_1, back)
                    .child(text(&a.bar_label(), scope))
                    .child(on),
            )
        };
        let song = div().flex_1().min_w_0().truncate();
        let mut list = scope.container();
        let tracks = a.info().tracks.iter().enumerate();
        let tracks = tracks
            .map(|(i, t)| track_row(i, t, a.ticked(&t.name), &mut list))
            .collect();
        let mut body = div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_2()
            .child(
                text(TITLE, scope)
                    .flex_none()
                    .font_weight(gpui::FontWeight::BOLD),
            )
            .child(row(SONG, song.child(text(&a.info().song, scope))).flex_none())
            .child(tempo.flex_none())
            .child(bar.flex_none())
            .child(
                scrolling(
                    "stems-tracks",
                    (TRACKS_MIN_HEIGHT, TRACKS_MAX_HEIGHT),
                    tracks,
                    &list,
                )
                .border_1()
                .border_color(rgb(colors::border()))
                .round_md()
                .px_2(),
            );
        let mut notes = scope.container();
        let mut rows: Vec<AnyElement> = problems(a.info())
            .map(|p| error_row(p, &mut notes))
            .collect();
        rows.extend(a.info().warnings.iter().map(|w| warning_row(w, &mut notes)));
        if !rows.is_empty() {
            body = body
                .child(scrolling("stems-notes", (0., NOTES_MAX_HEIGHT), rows, &notes).text_xs());
        }
        body.into_any_element()
    }

    fn buttons(&self, cx: &App) -> Vec<SheetButton> {
        let import = SheetButton::new(IMPORT, ButtonRole::Default);
        let ready = sheet(cx).is_some_and(StemsSheet::can_import);
        vec![
            SheetButton::new(CANCEL, ButtonRole::Cancel),
            if ready { import } else { import.disabled() },
        ]
    }

    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        if sheet(cx).is_some_and(StemsSheet::needs_tempo) {
            vec![self.tempo.focus_handle(cx)]
        } else {
            vec![]
        }
    }

    fn press(&mut self, index: usize, _: &mut Window, cx: &mut App) -> bool {
        if index == 0 {
            AppState::global(cx).update(cx, |s, cx| {
                s.store.hide_stems();
                cx.notify();
            });
            return true;
        }
        // The new project's window (or the refusal's alert) opens first,
        // outside this window's update, and the hidden sheet then goes
        // ([`present`]): a dialog that was the only window must not close
        // before, since off macOS the app quits with its last window.
        cx.defer(|cx| {
            let made = AppState::global(cx).update(cx, |s, cx| {
                cx.notify();
                s.store.start_stems_import()
            });
            crate::show(made, cx);
        });
        false
    }
}

/// File › Import Stems Folder…: panel #21, then the read of the folder off
/// the UI thread; the sheet shows once it landed ([`present`]). No panel
/// under the control channel.
pub fn choose_import(cx: &mut App) {
    if crate::control::channel_on(cx) {
        return;
    }
    let window = crate::alerts::front_window(cx);
    let place = PanelPlace::default();
    let chosen = crate::file_panels::choose(&panels::STEMS_FOLDER, place, window, cx);
    cx.spawn(async move |cx| {
        let answer = chosen.await;
        cx.update(|cx| match answer {
            Ok(Some(paths)) => {
                let Some(p) = paths.first() else { return };
                let path = p.to_string_lossy().into_owned();
                AppState::global(cx).update(cx, |s, cx| {
                    s.store.begin_stems_import(&path);
                    cx.notify();
                });
            }
            Ok(None) => {}
            Err(e) => crate::panel_failed(e, cx),
        });
    })
    .detach();
}

/// The sheet `window` shows; an error while the window is being updated.
fn shown_in(window: AnyWindowHandle, cx: &App) -> gpui::Result<Option<String>> {
    if let Some(w) = window.downcast::<DocumentWindow>() {
        return Ok(w.read(cx)?.sheet_label());
    }
    match window.downcast::<SheetDialog>() {
        Some(w) => Ok(w.read(cx)?.label()),
        None => Ok(None),
    }
}

fn take_down(window: AnyWindowHandle, cx: &mut App) {
    if let Some(w) = window.downcast::<DocumentWindow>() {
        w.update(cx, |v, window, cx| v.close_sheet(window, cx)).ok();
    } else {
        window
            .update(cx, |_, window, _| window.remove_window())
            .ok();
    }
}

/// Shows the sheet once its read landed, on one document window that is
/// `free` (the active one first, then the front document's), else in a
/// dialog window of its own; takes it down once hidden. Under the control
/// channel nothing shows, and a sheet that is up goes. Call it outside any
/// update.
pub fn present(cx: &mut App, free: impl Fn(AnyWindowHandle, &mut App) -> bool) {
    let wanted = !crate::control::channel_on(cx) && sheet(cx).is_some_and(StemsSheet::shown);
    let mut up = false;
    for w in cx.windows() {
        match shown_in(w, cx) {
            Ok(label) if label.as_deref() != Some(TITLE) => {}
            Ok(_) if wanted && !up => up = true,
            Ok(_) => take_down(w, cx),
            // It may have the sheet: left for the next call.
            Err(_) => up = true,
        }
    }
    if !wanted || up {
        return;
    }
    let active = cx.active_window();
    let state = AppState::global(cx).read(cx);
    let front = state.store.front();
    let mut windows: Vec<_> = state.document_windows().cloned().collect();
    windows.sort_by_key(|w| (Some(w.handle) != active, Some(w.doc) != front));
    for w in windows {
        let Some(handle) = w.document_window().filter(|_| free(w.handle, cx)) else {
            continue;
        };
        let sheet = Box::new(StemsImportSheet::new(cx));
        let shown = handle.update(cx, |v, window, cx| v.show_sheet(sheet, window, cx).is_ok());
        if shown.unwrap_or(false) {
            return;
        }
    }
    SheetDialog::open(Box::new(StemsImportSheet::new(cx)), cx);
}
