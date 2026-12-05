//! Every window of the app opens here, named [`APP_ID`] for the Linux
//! desktop: the menu entry's `StartupWMClass` and its icon match a window by
//! that name (packaging/linux/org.vizdaw.VizDAW.desktop).

use gpui::{App, Entity, Render, Window, WindowHandle, WindowOptions};

/// The app's id: the desktop entry's and the icon's file name on Linux, and
/// the bundle id of the macOS package.
pub const APP_ID: &str = "org.vizdaw.VizDAW";

/// GPUI's `open_window` with [`APP_ID`] as the window's app id: in the
/// options, which the Wayland backend reads, and set on the open window,
/// which the X11 backend writes as `WM_CLASS` (H6 Task 4, F8).
pub fn open_app_window<V: 'static + Render>(
    cx: &mut App,
    mut options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<WindowHandle<V>> {
    options.app_id = Some(APP_ID.into());
    let handle = cx.open_window(options, build)?;
    handle
        .update(cx, |_, window, _| window.set_app_id(APP_ID))
        .ok();
    Ok(handle)
}
