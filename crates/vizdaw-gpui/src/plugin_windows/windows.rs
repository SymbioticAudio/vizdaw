//! The Windows editor host (Win32). The plug-in window is a GPUI window; the
//! editor's parent is a container child window we make inside it, at (0,
//! header × scale), editor points × scale in size (`platform_windows::
//! window`). The container is made hidden and shown only while an editor is
//! open: a child window draws over its parent's content and takes the
//! clicks, so a shown one would hide the parameter list, "Loading…" and the
//! problem text. Close order: the editor closes, then the container is
//! destroyed, then GPUI destroys its window, so no plug-in ever draws into a
//! destroyed parent. A close that meets `Busy` parks the container (hidden,
//! under the message-only window): it survives GPUI's `DestroyWindow`
//! (which destroys children) until the retried close succeeds.
//!
//! The window is owned by its document's window (`GWLP_HWNDPARENT`), set by
//! us: Windows keeps it above its document's window and minimizes it with
//! it.

use gpui::{App, NativeView, Window};
use platform_windows::window as win32;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::HostError;
use super::trace::FocusFacts;

/// The `HWND` of a GPUI window; `Unsupported` without one (the test
/// platform).
fn hwnd(window: &Window) -> Result<isize, HostError> {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => Ok(h.hwnd.get()),
        Ok(_) => Err(HostError::Failed("not a Win32 window".into())),
        Err(_) => Err(HostError::Unsupported),
    }
}

fn px(points: f64, scale: f64) -> i32 {
    (points * scale).round() as i32
}

/// An open plug-in window's container window.
pub struct EditorHost {
    container: isize,
}

/// A container whose editor could not detach yet (`Busy`): under the
/// message-only window, hidden, alive until the retried close succeeds.
pub struct Parked {
    container: isize,
}

impl EditorHost {
    /// A hidden container under the header of `window`, filling the rest
    /// of it until the editor's size is known.
    pub fn create(window: &mut Window, _cx: &mut App) -> Result<EditorHost, HostError> {
        let parent = hwnd(window)?;
        let scale = f64::from(window.scale_factor());
        let view = window.viewport_size();
        let header = vizdaw_app::plugin_window::HEADER_HEIGHT;
        let width = px(f64::from(f32::from(view.width)), scale);
        let height = px(f64::from(f32::from(view.height)) - header, scale);
        let container =
            win32::create_container(parent, 0, px(header, scale), width.max(1), height.max(1))
                .map_err(|e| HostError::Failed(format!("the editor container: {e}")))?;
        Ok(EditorHost { container })
    }

    /// The window the plug-in's window is made inside (its `HWND`).
    pub fn parent(&self) -> u64 {
        self.container as u64
    }

    /// No GPUI element: the container is a child window over the window.
    pub fn native_view(&self) -> Option<&NativeView> {
        None
    }

    /// The trace's focus facts: only macOS reads any.
    pub(crate) fn focus_facts(&self, _window: &Window) -> Option<FocusFacts> {
        None
    }

    /// The trace's view health line: only macOS has one.
    pub(crate) fn describe_view(&self) -> Option<String> {
        None
    }

    /// Shows the container at (0, `header` points) at the editor's size in
    /// points, in `window`'s device pixels: an editor is open.
    pub fn show(&self, window: &Window, header: f64, editor: (f64, f64)) {
        let scale = f64::from(window.scale_factor());
        let (w, h) = (px(editor.0, scale), px(editor.1, scale));
        if let Err(e) =
            win32::show_container(self.container, 0, px(header, scale), w.max(1), h.max(1))
        {
            core_fsafe::app_log!("plug-in window: the container could not show: {e}");
        }
    }

    /// Hides the container: no editor is open, and what GPUI draws under
    /// it (the parameter list, the loading or problem text) shows and takes
    /// the clicks.
    pub fn hide(&self) {
        if let Err(e) = win32::hide_container(self.container) {
            core_fsafe::app_log!("plug-in window: the container could not hide: {e}");
        }
    }

    /// A menu of ours opens over the editor: the keyboard comes to our
    /// window if the editor has it.
    pub fn take_keyboard(&self) {
        if let Err(e) = win32::take_keyboard(self.container) {
            core_fsafe::app_log!("plug-in window: the keyboard could not be taken: {e}");
        }
    }

    /// The editor could not detach: the container goes under the
    /// message-only window, hidden, so GPUI destroying its window leaves it
    /// alive.
    pub fn park(self) -> Parked {
        if let Err(e) = win32::park_container(self.container) {
            core_fsafe::app_log!("plug-in window: the container could not be parked: {e}");
        }
        Parked {
            container: self.container,
        }
    }

    /// The editor is closed: the container goes.
    pub fn destroy(self) {
        if let Err(e) = win32::destroy_container(self.container) {
            core_fsafe::app_log!("plug-in window: the container could not be destroyed: {e}");
        }
    }

    /// Gives the keyboard to the editor's window (the container's first
    /// child); false while the plug-in has not made it yet, so the window
    /// tries again on a later frame.
    pub fn give_keyboard(&self, _window: &Window) -> bool {
        win32::give_keyboard(self.container).is_ok()
    }
}

impl Parked {
    /// The retried close succeeded: the container goes.
    pub fn destroy(self) {
        if let Err(e) = win32::destroy_container(self.container) {
            core_fsafe::app_log!("plug-in window: the container could not be destroyed: {e}");
        }
    }
}

/// Lets the user resize (and maximize) `window` only while `resizable`
/// (`WS_THICKFRAME | WS_MAXIMIZEBOX`); a fixed window keeps the `content`
/// size it was given.
pub fn set_resizable(window: &Window, resizable: bool, _content: (f64, f64)) {
    let Ok(id) = hwnd(window) else {
        return;
    };
    if let Err(e) = win32::set_resizable(id, resizable) {
        core_fsafe::app_log!("plug-in window: the frame style could not be set: {e}");
    }
}

/// The `HWND` of `window` (to name it as a plug-in window's owner).
pub fn window_id(window: &Window) -> Option<u64> {
    hwnd(window).ok().map(|h| h as u64)
}

/// `window` is owned by the window `owner` (its document's): Windows keeps
/// it above its document's window and minimizes it with it.
pub fn set_transient_for(window: &Window, owner: u64) {
    let Ok(id) = hwnd(window) else {
        return;
    };
    if let Err(e) = win32::set_owner(id, owner as isize) {
        core_fsafe::app_log!("plug-in window: the owner could not be set: {e}");
    }
}

/// The trace's app-wide observers: only macOS has any.
pub(crate) fn watch_app_focus() {}

/// The trace's window registry: only macOS keeps one.
pub(crate) fn note_window(_window: &Window, _slot: u64) {}

/// The trace's window registry: only macOS keeps one.
pub(crate) fn forget_window(_slot: u64) {}
