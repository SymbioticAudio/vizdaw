//! CLAP editors embed with the platform's native window API (GPUI spike
//! Task 6): Cocoa on macOS, X11 on Linux (also under XWayland), Win32 on
//! Windows.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
use clack_extensions::gui::GuiApiType;

#[test]
fn editor_api_is_platform_native() {
    let api = core_host::clap::editor_api();
    #[cfg(target_os = "macos")]
    assert_eq!(api, Some(GuiApiType::COCOA));
    #[cfg(target_os = "linux")]
    assert_eq!(api, Some(GuiApiType::X11));
    #[cfg(windows)]
    assert_eq!(api, Some(GuiApiType::WIN32));
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    assert_eq!(api, None);
}

#[test]
fn editor_platform_names_the_native_window_system() {
    let want = if cfg!(target_os = "macos") {
        "cocoa"
    } else if cfg!(target_os = "linux") {
        "x11"
    } else if cfg!(windows) {
        "win32"
    } else {
        ""
    };
    assert_eq!(core_host::editor_platform(), want);
}
