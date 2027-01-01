//! Torn-off editor windows (spec §3.7; Swift `S/EditorWindows.swift`): a
//! [`DocumentWindow`] of kind [`WindowKind::Editor`], one per window in
//! the document's layout, holding its own Piano Roll, List, Strip Chart
//! and Drum Grid views on its slot. This module opens, finds and reopens
//! them, and draws their header (the Editor picker and the target's
//! title, `S/DetailPane.swift:24-36`).

use gpui::{
    App, AppContext, Bounds, Context, IntoElement, ParentElement, StatefulInteractiveElement as _,
    Styled, WindowBounds, WindowHandle, WindowOptions, div, point, px, rgb, size,
};
use vizdaw_app::DocId;
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::editor::{DetailEditorKind, TornId};

use crate::app_state::{AppState, WindowKind};
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;
use crate::transport_bar::colors;

/// The editor picker's label (`S/DetailPane.swift:27`).
pub const EDITOR_PICKER: &str = "Editor";
/// The pane's tear-off button (`S/DetailPane.swift:39`).
pub const OPEN_IN_WINDOW: &str = "Open in Window";
/// A new window's size with no saved frame (`S/EditorWindows.swift:87`).
pub const WINDOW_SIZE: (f32, f32) = (720., 420.);
/// The picker's width, all four segments (`S/DetailPane.swift:32`).
const PICKER_WIDTH: f32 = 380.;

/// The command that opens `kind` in a window (`editors.<kind>_window`).
pub fn window_command(kind: DetailEditorKind) -> &'static str {
    vizdaw_app::commands::WINDOW_COMMANDS
        .iter()
        .find(|(_, k)| *k == kind)
        .map_or("editors.piano_roll_window", |(id, _)| id)
}

/// Opens `doc`'s editor window `id` (the layout's), or brings the open one
/// to the front, never a second (`S/EditorWindows.swift:17-20`). It opens
/// at the saved frame, else 720 × 420 centred on the screen
/// (`:86-106`), kept inside the screen's visible area. A failure is the
/// alert "Window Failed"; `None` then, or when the document or its window
/// is gone. Call it outside `AppState::update`.
pub fn open_editor_window(
    doc: DocId,
    id: TornId,
    cx: &mut App,
) -> Option<WindowHandle<DocumentWindow>> {
    let app = AppState::global(cx);
    if let Some(handle) = app
        .read(cx)
        .editor_window_of(doc, id)
        .and_then(|w| w.document_window())
    {
        handle
            .update(cx, |_, window, _| window.activate_window())
            .ok()?;
        return Some(handle);
    }
    let (frame, title) = {
        let s = app.read(cx);
        let d = s.store.document(doc)?;
        let w = d.editor_window(id)?;
        (w.frame, crate::app_state::editor_window_title(d, id)?)
    };
    let token = app.update(cx, |s, _| s.new_token());
    let visible = cx.primary_display().map(|d| d.visible_bounds());
    let bounds = match frame {
        Some([x, y, w, h]) => Bounds {
            origin: point(px(x as f32), px(y as f32)),
            size: size(px(w as f32), px(h as f32)),
        },
        None => Bounds::centered(None, size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)), cx),
    };
    let bounds = clamped(bounds, visible);
    let state = app.clone();
    let opened = crate::open_app_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| DocumentWindow::new(state, doc, token, WindowKind::Editor(id), window, cx))
        },
    );
    let handle = match opened {
        Ok(h) => h,
        Err(e) => {
            app.update(cx, |s, cx| {
                s.store
                    .post_alert(AlertItem::new("Window Failed", e.to_string()));
                cx.notify();
            });
            return None;
        }
    };
    app.update(cx, |s, cx| {
        s.add_window(doc, token, handle, WindowKind::Editor(id));
        s.store.focus_document(doc, token);
        cx.notify();
    });
    handle
        .update(cx, |v, window, cx| {
            window.focus(&v.focus, cx);
            window.activate_window();
        })
        .ok();
    Some(handle)
}

/// Every editor window `doc`'s layout holds opens (`S/EditorWindows.swift:
/// 51-55`): the project was saved with them open.
pub(crate) fn reopen_saved(doc: DocId, cx: &mut App) {
    let ids: Vec<TornId> = AppState::global(cx)
        .read(cx)
        .store
        .document(doc)
        .map(|d| d.editor_windows().iter().map(|w| w.id).collect())
        .unwrap_or_default();
    for id in ids {
        open_editor_window(doc, id, cx);
    }
}

/// `b` kept inside `visible`: no larger than it, and moved into it (as
/// [`crate::shell::default_window_size`] keeps a new window's size).
fn clamped(b: Bounds<gpui::Pixels>, visible: Option<Bounds<gpui::Pixels>>) -> Bounds<gpui::Pixels> {
    let Some(v) = visible else {
        return b;
    };
    let w = b.size.width.min(v.size.width);
    let h = b.size.height.min(v.size.height);
    let x = b
        .origin
        .x
        .max(v.origin.x)
        .min(v.origin.x + v.size.width - w);
    let y = b
        .origin
        .y
        .max(v.origin.y)
        .min(v.origin.y + v.size.height - h);
    Bounds {
        origin: point(x, y),
        size: size(w, h),
    }
}

/// The window's header (`S/DetailPane.swift:24-36`): the group "Editor"
/// holding a segment per editor, 380 wide in all, the current one
/// selected (Ruling 9); then the target's title. `in_song`: the song has a
/// pattern, beside which the Step Editor shows.
pub(crate) fn header(
    id: TornId,
    kind: DetailEditorKind,
    target: &str,
    in_song: bool,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> impl IntoElement + use<> {
    let mut group = scope.container();
    let kinds: Vec<DetailEditorKind> = DetailEditorKind::ALL
        .into_iter()
        .filter(|k| k.is_available(in_song) || *k == kind)
        .collect();
    let gaps = kinds.len().saturating_sub(1) as f32;
    let segment = (PICKER_WIDTH - gaps) / kinds.len() as f32;
    let mut picker = div()
        .relative()
        .flex()
        .flex_row()
        .flex_none()
        .gap(px(1.))
        .child(group.this("group", EDITOR_PICKER, true));
    for (i, k) in kinds.into_iter().enumerate() {
        picker = picker.child(
            crate::arrangement::bar_button(
                ("editor-picker", i),
                k.title(),
                k.title(),
                segment,
                k == kind,
                None,
                &mut group,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.with_model(cx, |d| d.set_window_kind(id, k));
            })),
        );
    }
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap_2()
        .px(px(8.))
        .py(px(4.))
        .child(picker)
        .child(
            div()
                .relative()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(rgb(colors::text()))
                .child(target.to_owned())
                .child(scope.control("text", target, true)),
        )
}
