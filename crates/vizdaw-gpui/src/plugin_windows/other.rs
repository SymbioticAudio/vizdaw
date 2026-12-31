//! Platforms without a plug-in editor host yet: every editor window shows
//! its parameters.

use gpui::{App, NativeView, Window};

use super::HostError;
use super::trace::FocusFacts;

pub struct EditorHost;

pub struct Parked;

impl EditorHost {
    pub fn create(_window: &mut Window, _cx: &mut App) -> Result<EditorHost, HostError> {
        Err(HostError::Unsupported)
    }

    pub fn parent(&self) -> u64 {
        0
    }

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

    pub fn show(&self, _window: &Window, _header: f64, _editor: (f64, f64)) {}

    pub fn hide(&self) {}

    pub fn take_keyboard(&self) {}

    pub fn park(self) -> Parked {
        Parked
    }

    pub fn destroy(self) {}

    /// Only macOS moves the keyboard to the plug-in's view.
    pub fn give_keyboard(&self, _window: &Window) -> bool {
        true
    }
}

impl Parked {
    pub fn destroy(self) {}
}

pub fn set_resizable(_window: &Window, _resizable: bool, _content: (f64, f64)) {}

pub fn window_id(_window: &Window) -> Option<u64> {
    None
}

pub fn set_transient_for(_window: &Window, _owner: u64) {}

/// The trace's app-wide observers: only macOS has any.
pub(crate) fn watch_app_focus() {}

/// The trace's window registry: only macOS keeps one.
pub(crate) fn note_window(_window: &Window, _slot: u64) {}

/// The trace's window registry: only macOS keeps one.
pub(crate) fn forget_window(_slot: u64) {}
