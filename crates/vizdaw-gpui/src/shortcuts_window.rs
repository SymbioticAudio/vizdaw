//! The Keyboard Shortcuts window (Help slice, spec ruling 1): one per
//! app, from Help › Keyboard Shortcuts (`help.shortcuts`). Every command,
//! grouped by its menu as Settings › Keys groups them, with the key it has
//! now (the user's keys included) or the dash, and a Manual link to the
//! section about it. Over the list a search field filters it (title, id,
//! menu or key), Edit in Settings › (`keys.edit`) and Print or Save as
//! PDF… (`help.print_shortcuts`). The window follows the keymap while it
//! is open. Help changes no song.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use core_control::bindings::Keymap;
use core_control::{ControlError, ErrorCode};
use gpui::{
    AnyElement, App, AppContext, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, Global, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowHandle, WindowOptions, div, px, relative, rgb, size,
};
use vizdaw_app::shortcuts::{self, ShortcutGroup, ShortcutRow};

use crate::app_state::AppState;
use crate::menus::{self, CloseWindow};
use crate::registry::{Does, RegistryScope, SharedRegistry};
use crate::settings_window::{SettingsTab, open_settings};
use crate::strip_palette::tokens;
use crate::text_input::TextInput;

pub use vizdaw_app::shortcuts::NO_KEY;

/// The window's title.
pub const TITLE: &str = "Keyboard Shortcuts";
/// The search field's label (and placeholder).
pub const SEARCH: &str = "Search shortcuts";
/// The button that opens Settings › Keys.
pub const EDIT: &str = "Edit in Settings \u{203a}";
/// The button that prints the list or saves it as a PDF.
pub const PRINT: &str = "Print or Save as PDF\u{2026}";
/// A line's link to the manual section about its command.
pub const MANUAL: &str = "Manual";
/// What the list says when the filter finds nothing.
pub const NO_MATCHES: &str = "No commands match.";
/// The root's key context: `SettingsWindow`, so no document key acts in
/// it and ⌘W closes it.
const CONTEXT: &str = "SettingsWindow ShortcutsWindow";

/// The size it opens at, and its least.
const OPEN_WIDTH: f32 = 640.;
const OPEN_HEIGHT: f32 = 680.;
const MIN_WIDTH: f32 = 520.;
const MIN_HEIGHT: f32 = 360.;

/// The open Keyboard Shortcuts window.
pub fn open_window(cx: &App) -> Option<WindowHandle<ShortcutsWindow>> {
    AppState::global(cx).read(cx).shortcuts_window
}

/// The Keyboard Shortcuts view.
pub struct ShortcutsWindow {
    search: Entity<TextInput>,
    registry: SharedRegistry,
    focus: FocusHandle,
    /// The field's text the groups were made with.
    filter: String,
    /// The keymap the groups were made with.
    keymap: Keymap,
    /// Whether an open song has a looper, whose commands then show.
    beside_looper: bool,
    /// The commands shown, by menu.
    groups: Vec<ShortcutGroup>,
    /// The selected line's command.
    selected: Option<&'static str>,
    /// The line under the list (a button's refusal).
    status: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl ShortcutsWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.on_release(|_, cx| {
            AppState::global(cx).update(cx, |s, _| s.shortcuts_window = None);
        })
        .detach();
        let search = cx.new(|cx| TextInput::new(SEARCH, cx));
        // Typing goes to the field from the start.
        window.focus(&search.focus_handle(cx), cx);
        let app = AppState::global(cx);
        let subscriptions = vec![
            // A key changed in Settings › Keys or a keys file: rebuild.
            cx.observe(&app, |this: &mut Self, app, cx| {
                let app = app.read(cx);
                let (keys, beside_looper) = (app.keys.keymap(), app.store.has_looper());
                if *keys != this.keymap || beside_looper != this.beside_looper {
                    this.keymap = keys.clone();
                    this.beside_looper = beside_looper;
                    this.rebuild();
                    cx.notify();
                }
            }),
            // The list follows the field.
            cx.observe(&search, |this: &mut Self, field, cx| {
                let text = field.read(cx).text();
                if text != this.filter {
                    this.filter = text.to_owned();
                    this.rebuild();
                    cx.notify();
                }
            }),
        ];
        let keymap = app.read(cx).keys.keymap().clone();
        let beside_looper = app.read(cx).store.has_looper();
        let mut view = ShortcutsWindow {
            search,
            registry: SharedRegistry::default(),
            focus,
            filter: String::new(),
            keymap,
            beside_looper,
            groups: vec![],
            selected: None,
            status: None,
            _subscriptions: subscriptions,
        };
        view.rebuild();
        view
    }

    /// The elements this window drew last.
    pub fn registry(&self) -> &SharedRegistry {
        &self.registry
    }

    /// The search field's text.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The selected line's command, if any.
    pub fn selected(&self) -> Option<&'static str> {
        self.selected
    }

    /// The line under the list, if any.
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// The groups again, from the keymap and the filter.
    fn rebuild(&mut self) {
        let keymap = &self.keymap;
        let mac = cfg!(target_os = "macos");
        self.groups = shortcuts::groups(
            keymap.table(),
            |id| menus::key_text(id, keymap, mac),
            &self.filter,
            self.beside_looper,
        );
    }

    fn top_bar(
        &self,
        scope: &mut RegistryScope,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let mut scope = scope.container();
        let text = self.search.read(cx).text().to_owned();
        let focused = self.search.focus_handle(cx).is_focused(window);
        let field = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(self.search.clone())
            .child(scope.control_with("textfield", SEARCH, true, Some(&text), focused));
        let edit = button("shortcuts-edit", EDIT, "keys.edit", &mut scope).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                let command = this.selected;
                cx.defer(move |cx| edit_keys(command, cx));
            },
        ));
        let print = button("shortcuts-print", PRINT, "help.print_shortcuts", &mut scope).on_click(
            cx.listener(|this, _: &ClickEvent, _, cx| {
                let line = print_shortcuts(cx).err().map(|e| e.message);
                if this.status != line {
                    this.status = line;
                    cx.notify();
                }
            }),
        );
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap_2()
            .p_2()
            .bg(rgb(t.surface_panel))
            .border_b_1()
            .border_color(t.separator)
            .child(field)
            .child(edit)
            .child(print)
            .into_any_element()
    }

    fn list(&self, scope: &mut RegistryScope, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens();
        let mut scope = scope.container();
        let mut list = div()
            .id("shortcuts-list")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py_1()
            .bg(rgb(t.surface_inset));
        if self.groups.is_empty() {
            list = list.child(
                div()
                    .relative()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .text_color(rgb(t.text_secondary))
                    .child(NO_MATCHES)
                    .child(scope.control("text", NO_MATCHES, true)),
            );
        }
        let mut n = 0usize;
        for g in &self.groups {
            list = list.child(
                div()
                    .relative()
                    .flex_none()
                    .px_3()
                    .pt(px(10.))
                    .pb(px(4.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(g.menu)
                    .child(scope.control("heading", g.menu, true)),
            );
            for r in &g.rows {
                list = list.child(self.row(n, g.menu, r, &mut scope, cx));
                n += 1;
            }
        }
        list.child(scope.clip()).into_any_element()
    }

    fn row(
        &self,
        n: usize,
        menu: &str,
        r: &ShortcutRow,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let mut row = scope.container();
        let selected = self.selected == Some(r.id);
        let label = format!("{menu} \u{203a} {}", r.title);
        let key = r.keys.as_deref().unwrap_or(NO_KEY);
        let id = r.id;
        let link = r.manual.map(|(page, anchor)| {
            let target = if anchor.is_empty() {
                page.to_owned()
            } else {
                format!("{page}#{anchor}")
            };
            let colour = if selected { t.on_accent } else { t.accent };
            div()
                .id(("shortcuts-manual", n))
                .relative()
                .flex_none()
                .text_size(px(12.))
                .text_color(rgb(colour))
                .cursor_pointer()
                .hover(|d| d.underline())
                .child(MANUAL)
                .child(row.control_doing(
                    "link",
                    MANUAL,
                    true,
                    false,
                    Some(Does::Command("help.manual")),
                ))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let target = target.clone();
                    cx.defer(move |cx| crate::manual_window::open_manual(Some(&target), cx));
                }))
        });
        let chip = div()
            .relative()
            .flex_none()
            .px(px(5.))
            .rounded(px(t.radius))
            .border_1()
            .border_color(t.separator)
            .bg(rgb(t.surface_raised))
            .text_color(rgb(t.text_secondary))
            .text_size(px(12.))
            .line_height(relative(1.4))
            .font_family(crate::fonts::MONO)
            .child(key.to_owned())
            .child(row.control_with("key", r.title, true, Some(key), false));
        let base = div()
            .id(("shortcuts-row", n))
            .relative()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .mx_1()
            .px_2()
            .py(px(3.))
            .rounded(px(t.radius))
            .cursor_pointer();
        let base = if selected {
            base.bg(rgb(t.accent)).text_color(rgb(t.on_accent))
        } else {
            base.text_color(rgb(t.text_primary))
                .hover(|h| h.bg(rgb(t.surface_raised)))
        };
        base.child(div().flex_1().min_w_0().truncate().child(r.title))
            .child(chip)
            .children(link)
            .child(row.this_selected("row", &label, true, selected))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.selected = Some(id);
                cx.notify();
            }))
            .into_any_element()
    }
}

/// A top bar button that runs command `id`.
fn button(
    element: &'static str,
    label: &'static str,
    id: &'static str,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    let t = tokens();
    div()
        .id(element)
        .relative()
        .flex_none()
        .px_2()
        .py(px(2.))
        .rounded(px(t.radius))
        .border_1()
        .border_color(t.separator)
        .bg(rgb(t.surface_raised))
        .text_color(rgb(t.text_primary))
        .cursor_pointer()
        .child(label)
        .child(scope.control_doing("button", label, true, false, Some(Does::Command(id))))
}

impl Focusable for ShortcutsWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ShortcutsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens();
        let mut scope = RegistryScope::root(&self.registry);
        let top = self.top_bar(&mut scope, window, cx);
        let list = self.list(&mut scope, cx);
        let status = self.status.clone().map(|line| {
            div()
                .relative()
                .flex_none()
                .px_3()
                .py_2()
                .text_size(px(12.))
                .text_color(rgb(t.text_secondary))
                .border_t_1()
                .border_color(t.separator)
                .child(line.clone())
                .child(scope.control("text", &line, true))
        });
        crate::co_producer::probe::watch_input(div())
            .id("shortcuts")
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(crate::settings_window::background()))
            .text_color(rgb(t.text_primary))
            .text_size(px(13.))
            .child(top)
            .child(list)
            .children(status)
    }
}

/// Help › Keyboard Shortcuts (`help.shortcuts`): opens the window, or
/// brings the open one to the front. Call it outside `AppState::update`.
pub fn open_shortcuts(cx: &mut App) {
    let app = AppState::global(cx);
    if let Some(h) = app.read(cx).shortcuts_window {
        if h.update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return;
        }
        // The window is gone and its handle stale: forget it, open anew.
        app.update(cx, |s, _| s.shortcuts_window = None);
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
        |window, cx| cx.new(|cx| ShortcutsWindow::new(window, cx)),
    );
    match opened {
        Ok(h) => {
            app.update(cx, |s, cx| {
                s.shortcuts_window = Some(h);
                cx.notify();
            });
        }
        Err(e) => {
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

/// Edit in Settings › (`keys.edit`): opens Settings on Keys with `command`
/// selected there, or with nothing selected when there is none.
pub fn edit_keys(command: Option<&str>, cx: &mut App) {
    match command {
        Some(id) => crate::settings_window::open_settings_keys_at(id, cx),
        None => open_settings(Some(SettingsTab::Keys), cx),
    }
}

/// What an opener is: the file's path and the app.
pub type OpenFn = Rc<dyn Fn(&Path, &mut App)>;

/// How the sheet is opened: the file's path and the app. The default hands
/// `file://<path>` to the system (the browser, which prints it on load);
/// a test installs its own so no browser opens.
#[derive(Clone)]
pub struct Opener(pub OpenFn);

impl Global for Opener {}

/// Where the sheet is written, when it is not the system's temp directory
/// (a test sets it).
#[derive(Clone)]
pub struct PrintDir(pub PathBuf);

impl Global for PrintDir {}

/// The URL that opens the file at `path`: `file://` and the path, with
/// forward slashes (`file:///C:/…` on Windows), the characters a URL
/// reads specially percent-encoded.
pub fn file_url(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if !text.starts_with('/') {
        text.insert(0, '/');
    }
    let mut out = String::from("file://");
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(b as char)
            }
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Print or Save as PDF… (`help.print_shortcuts`): writes the cheat sheet
/// with the keys the user has now to a new file in the temp directory and
/// opens it, so the browser's print dialog (which saves a PDF too) comes
/// up. Answers `unavailable` when the file cannot be written.
pub fn print_shortcuts(cx: &mut App) -> Result<(), ControlError> {
    let keymap = AppState::global(cx).read(cx).keys.keymap().clone();
    let mac = cfg!(target_os = "macos");
    let beside_looper = AppState::global(cx).read(cx).store.has_looper();
    let keys = |id: &str| menus::key_text(id, &keymap, mac);
    let groups = shortcuts::groups(keymap.table(), keys, "", beside_looper);
    let html = shortcuts::cheat_sheet_html(&groups, env!("CARGO_PKG_VERSION"));
    let dir = cx
        .try_global::<PrintDir>()
        .map_or_else(std::env::temp_dir, |d| d.0.clone());
    let path = shortcuts::cheat_sheet_path(&dir);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut f| f.write_all(html.as_bytes()));
    if let Err(e) = written {
        return Err(ControlError::new(
            ErrorCode::Unavailable,
            format!("Could not write the shortcuts sheet: {e}."),
        ));
    }
    match cx.try_global::<Opener>().cloned() {
        Some(Opener(open)) => open(&path, cx),
        None => cx.open_url(&file_url(&path)),
    }
    Ok(())
}
