//! VizDAW › Licences… (Swift `LicencesView`, `S/LicencesWindow.swift`;
//! `Window("Licences", id: "licences")`, `S/VizDAWApp.swift:262-265`): one
//! per app. The licence files on the left, the chosen one's text on the
//! right. THIRD-PARTY.txt runs to some hundred kilobytes, so the text is
//! one list item per line and only the lines in view are built.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext, Bounds, ClickEvent, Context, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, ListAlignment, ListState, ParentElement, Render,
    StatefulInteractiveElement, Styled, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, actions, div, list, px, rgb, size,
};
use vizdaw_app::licences::{FILES_LABEL, LicencesModel, TEXT_LABEL, TITLE};

use crate::menus::CloseWindow;
use crate::registry::{RegistryScope, SharedRegistry};
use crate::strip_palette::tokens;

actions!(vizdaw, [OpenLicences]);

/// The window's key context: it holds `SettingsWindow`, so no document
/// key acts in it and ⌘W closes it.
const CONTEXT: &str = "SettingsWindow Licences";
/// The size it opens at (`S/VizDAWApp.swift:265`).
const OPEN_WIDTH: f32 = 900.;
const OPEN_HEIGHT: f32 = 600.;
/// The least size (`S/LicencesWindow.swift:29`).
pub const MIN_WIDTH: f32 = 680.;
pub const MIN_HEIGHT: f32 = 420.;
/// The file list's width (`:22`, 200 to 360 ideal 240) and the text's
/// least (`:25`).
const LIST_WIDTH: f32 = 240.;
const TEXT_MIN_WIDTH: f32 = 420.;
/// How far past the view the list builds lines.
const OVERDRAW: f32 = 400.;

/// The app's licence folder, set at install (`None`: the exe's place is
/// unknown).
pub struct LicencesFolder(pub Option<PathBuf>);

impl Global for LicencesFolder {}

/// The open window, if any; the window's release clears it.
#[derive(Default)]
struct OpenWindow(Option<WindowHandle<LicencesWindow>>);

impl Global for OpenWindow {}

/// The open Licences window.
pub fn open_window(cx: &App) -> Option<WindowHandle<LicencesWindow>> {
    cx.try_global::<OpenWindow>().and_then(|w| w.0)
}

/// The Licences view.
pub struct LicencesWindow {
    model: LicencesModel,
    /// The shown text, a line each.
    text: Arc<[String]>,
    list: ListState,
    registry: SharedRegistry,
    focus: FocusHandle,
    /// The line items the last frame built.
    drawn: Rc<Cell<usize>>,
}

fn lines_of(text: &str) -> Arc<[String]> {
    text.lines().map(str::to_owned).collect()
}

impl LicencesWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // ⌘W reaches the window's root through its focus.
        window.focus(&focus, cx);
        cx.on_release(|_, cx| cx.set_global(OpenWindow(None)))
            .detach();
        let folder = cx.try_global::<LicencesFolder>().and_then(|f| f.0.clone());
        let mut model = LicencesModel::new(folder.as_deref(), cfg!(target_os = "macos"));
        let text = lines_of(&model.text());
        LicencesWindow {
            list: ListState::new(text.len(), ListAlignment::Top, px(OVERDRAW)),
            model,
            text,
            registry: SharedRegistry::default(),
            focus,
            drawn: Rc::default(),
        }
    }

    /// The files and the selection.
    pub fn model(&self) -> &LicencesModel {
        &self.model
    }

    /// The elements this window drew last.
    pub fn registry(&self) -> &SharedRegistry {
        &self.registry
    }

    /// The text shown, whole (a test seam).
    pub fn text_shown(&self) -> String {
        self.text.join("\n")
    }

    /// The line items the last frame built (a test seam).
    pub fn lines_drawn(&self) -> usize {
        self.drawn.get()
    }

    /// Shows file `id`: the text is rebuilt here, at the click, never in
    /// render.
    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.model.selection.as_deref() == Some(id.as_str()) {
            return;
        }
        self.model.selection = Some(id);
        self.text = lines_of(&self.model.text());
        self.list.reset(self.text.len());
        cx.notify();
    }

    fn files(&self, scope: &mut RegistryScope, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens();
        let mut group = scope.container();
        let mut rows = group.container();
        let mut col = div()
            .id("licence-files")
            .relative()
            .flex_none()
            .w(px(LIST_WIDTH))
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .bg(rgb(t.surface_panel))
            .border_r_1()
            .border_color(t.separator)
            .child(group.this("group", FILES_LABEL, true))
            .child(rows.clip());
        for (n, e) in self.model.entries.iter().enumerate() {
            let selected = self.model.selection.as_deref() == Some(e.id.as_str());
            let id = e.id.clone();
            let row = rows.container();
            col = col.child(
                div()
                    .id(("licence-row", n))
                    .relative()
                    .flex_none()
                    .px_2()
                    .py(px(4.))
                    .truncate()
                    .cursor_pointer()
                    .map_selected(selected)
                    .child(e.title.clone())
                    .child(row.this_selected("row", &e.title, true, selected))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select(id.clone(), cx);
                    })),
            );
        }
        col.into_any_element()
    }

    fn text_pane(&self, scope: &mut RegistryScope) -> AnyElement {
        let t = tokens();
        let group = scope.container();
        let lines = self.text.clone();
        let drawn = self.drawn.clone();
        drawn.set(0);
        let body = list(self.list.clone(), move |i, window, _| {
            drawn.set(drawn.get() + 1);
            // An empty line keeps one line's height.
            div()
                .w_full()
                .min_h(window.line_height())
                .child(lines[i].clone())
                .into_any_element()
        })
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_w(px(TEXT_MIN_WIDTH))
            .h_full()
            .overflow_hidden()
            .bg(rgb(t.surface_inset))
            .text_color(rgb(t.text_primary))
            .p_2()
            .child(group.this("group", TEXT_LABEL, true))
            .child(body)
            .into_any_element()
    }
}

/// The selected row's look.
trait SelectedRow: Styled + Sized {
    fn map_selected(self, selected: bool) -> Self {
        let t = tokens();
        if selected {
            self.bg(rgb(t.accent)).text_color(rgb(t.on_accent))
        } else {
            self.text_color(rgb(t.text_primary))
        }
    }
}

impl<T: Styled + Sized> SelectedRow for T {}

impl Focusable for LicencesWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LicencesWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens();
        let mut scope = RegistryScope::root(&self.registry);
        let files = self.files(&mut scope, cx);
        let text = self.text_pane(&mut scope);
        div()
            .id("licences")
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(crate::settings_window::background()))
            .text_color(rgb(t.text_primary))
            .text_size(px(13.))
            .child(files)
            .child(text)
    }
}

/// Opens Licences (VizDAW › Licences…), or brings the open one to the
/// front. Call it outside `AppState::update`.
pub fn open_licences(cx: &mut App) {
    if let Some(h) = open_window(cx) {
        if h.update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return;
        }
        // The window is gone and its handle stale: forget it, open anew.
        cx.set_global(OpenWindow(None));
    }
    let bounds = Bounds::centered(None, size(px(OPEN_WIDTH), px(OPEN_HEIGHT)), cx);
    let opened = crate::open_app_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            titlebar: Some(TitlebarOptions {
                title: Some(TITLE.into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| LicencesWindow::new(window, cx)),
    );
    match opened {
        Ok(h) => cx.set_global(OpenWindow(Some(h))),
        Err(e) => {
            let app = crate::AppState::global(cx);
            app.update(cx, |s, cx| {
                s.store.post_alert(vizdaw_app::alerts::AlertItem::new(
                    "Window Failed",
                    e.to_string(),
                ));
                cx.notify();
            });
            crate::alerts::present(cx);
        }
    }
}
