//! Windows of the app's own: a message box, for a failure before the app has
//! a window, and the plug-in editor's container.
//!
//! **The container** is a child window of a plug-in window, under its header,
//! that a plug-in's editor makes its own window inside (a VST3 `HWND` view or
//! a CLAP `win32` GUI). It is made hidden and shown only while an editor is
//! open, as a child window draws over its parent and takes its clicks. A
//! container whose editor cannot detach yet is parked: hidden, under the
//! message-only window, so the plug-in window's destruction (which destroys
//! its children) leaves it alive until the editor's retried close. A window
//! handle (`HWND`) is passed as `isize`.

use std::io;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{GetLastError, HWND, SetLastError};
use windows_sys::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_CHILD, GW_HWNDNEXT, GWL_STYLE,
    GWLP_HWNDPARENT, GetParent, GetWindow, GetWindowLongPtrW, HWND_MESSAGE, IsChild, IsWindow,
    MB_ICONERROR, MB_OK, MessageBoxW, RegisterClassW, SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetParent, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WINDOW_LONG_PTR_INDEX, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
    WS_CLIPSIBLINGS, WS_MAXIMIZEBOX, WS_THICKFRAME,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Shows an error box with an OK button and waits for it to close.
pub fn show_error(title: &str, text: &str) {
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call,
    // and a null owner window is allowed.
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// The container's window class name.
const CLASS: &str = "VizDAWEditorHost";

fn hwnd(h: isize) -> HWND {
    h as HWND
}

/// `Ok` if `ok`, else the last error.
fn check(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The container's class name, registered once for the process (in the
/// app's own module, which is never unloaded).
fn class() -> io::Result<&'static [u16]> {
    static NAME: OnceLock<Result<Vec<u16>, i32>> = OnceLock::new();
    let r = NAME.get_or_init(|| {
        let name = wide(CLASS);
        // SAFETY: a null module name is this process's own module; the
        // class name outlives the call; `DefWindowProcW` is the procedure.
        let atom = unsafe {
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(DefWindowProcW),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: GetModuleHandleW(null()),
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
                lpszMenuName: null(),
                lpszClassName: name.as_ptr(),
            };
            RegisterClassW(&wc)
        };
        if atom == 0 {
            // SAFETY: reads this thread's last error.
            Err(unsafe { GetLastError() } as i32)
        } else {
            Ok(name)
        }
    });
    match r {
        Ok(name) => Ok(name.as_slice()),
        Err(code) => Err(io::Error::from_raw_os_error(*code)),
    }
}

/// A hidden container under `parent` at (`x`, `y`), `w` × `h`, in
/// `parent`'s client pixels: `WS_CHILD | WS_CLIPCHILDREN |
/// WS_CLIPSIBLINGS`, of the `"VizDAWEditorHost"` class (registered once).
pub fn create_container(parent: isize, x: i32, y: i32, w: i32, h: i32) -> io::Result<isize> {
    let class = class()?;
    // SAFETY: a registered class name that outlives the call; `parent` is
    // the caller's window (an invalid one fails the call); no menu, no
    // creation data.
    let c = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            null(),
            WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            x,
            y,
            w.max(1),
            h.max(1),
            hwnd(parent),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if c.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(c as isize)
}

/// Shows the container at (`x`, `y`), `w` × `h`, in its parent's client
/// pixels: an editor is open.
pub fn show_container(c: isize, x: i32, y: i32, w: i32, h: i32) -> io::Result<()> {
    // SAFETY: the caller's container (an invalid handle fails the call).
    check(
        unsafe {
            SetWindowPos(
                hwnd(c),
                null_mut(),
                x,
                y,
                w.max(1),
                h.max(1),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        } != 0,
    )
}

/// Hides the container: no editor is open, and what the plug-in window
/// draws under it shows and takes the clicks.
pub fn hide_container(c: isize) -> io::Result<()> {
    if !is_window(c) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no such window"));
    }
    // SAFETY: a live window; `ShowWindow` answers its old visibility, not
    // an error.
    unsafe { ShowWindow(hwnd(c), SW_HIDE) };
    Ok(())
}

/// Parks the container: hidden, under the message-only window, so its old
/// parent's destruction leaves it alive.
pub fn park_container(c: isize) -> io::Result<()> {
    hide_container(c)?;
    // SAFETY: a live window, moved under the system's message-only window.
    check(!unsafe { SetParent(hwnd(c), HWND_MESSAGE) }.is_null())
}

/// Destroys the container (and any editor window still inside it).
pub fn destroy_container(c: isize) -> io::Result<()> {
    // SAFETY: the caller's container (an invalid handle fails the call).
    check(unsafe { DestroyWindow(hwnd(c)) } != 0)
}

/// Gives the keyboard to the first window inside the container (the
/// plug-in's editor); an error while it has none.
pub fn give_keyboard(c: isize) -> io::Result<()> {
    // SAFETY: `GetWindow` takes any handle and answers null for none.
    let first = unsafe { GetWindow(hwnd(c), GW_CHILD) };
    if first.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no editor window yet",
        ));
    }
    // SAFETY: a live window. `SetFocus` answers the window that had the
    // keyboard, null when none did, so only the last error tells.
    unsafe {
        SetLastError(0);
        SetFocus(first);
    }
    // SAFETY: reads this thread's last error.
    check(unsafe { GetLastError() } == 0)
}

/// Moves the keyboard to the container's parent (the plug-in window) when
/// the container, or a window inside it, has it.
pub fn take_keyboard(c: isize) -> io::Result<()> {
    // SAFETY: `GetFocus` answers this thread's window with the keyboard or
    // null; `IsChild` takes any handles.
    let inside = unsafe {
        let focus = GetFocus();
        !focus.is_null() && (focus == hwnd(c) || IsChild(hwnd(c), focus) != 0)
    };
    if !inside {
        return Ok(());
    }
    // SAFETY: the container is live, as it or its child has the keyboard,
    // and it is a child window, so it has a parent. As in
    // `give_keyboard`, only the last error tells.
    unsafe {
        SetLastError(0);
        SetFocus(GetParent(hwnd(c)));
    }
    // SAFETY: reads this thread's last error.
    check(unsafe { GetLastError() } == 0)
}

/// Lets the user resize the top-level window `top` (and maximize it) only
/// while `resizable`: toggles `WS_THICKFRAME | WS_MAXIMIZEBOX`.
pub fn set_resizable(top: isize, resizable: bool) -> io::Result<()> {
    const BITS: u32 = WS_THICKFRAME | WS_MAXIMIZEBOX;
    // SAFETY: the caller's window; 0 with an error set means failure.
    let style = unsafe {
        SetLastError(0);
        GetWindowLongPtrW(hwnd(top), GWL_STYLE)
    };
    // SAFETY: reads this thread's last error.
    if style == 0 && unsafe { GetLastError() } != 0 {
        return Err(io::Error::last_os_error());
    }
    let old = style as u32;
    let new = if resizable { old | BITS } else { old & !BITS };
    if new == old {
        return Ok(());
    }
    set_long(top, GWL_STYLE, new as isize)?;
    // SAFETY: a live window; its frame is redrawn for the new style.
    check(
        unsafe {
            SetWindowPos(
                hwnd(top),
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        } != 0,
    )
}

/// Makes `owner` the owner of the top-level window `top`
/// (`GWLP_HWNDPARENT`): `top` stays above it and is minimized with it.
pub fn set_owner(top: isize, owner: isize) -> io::Result<()> {
    set_long(top, GWLP_HWNDPARENT, owner)
}

fn set_long(w: isize, index: WINDOW_LONG_PTR_INDEX, value: isize) -> io::Result<()> {
    // SAFETY: the caller's window; 0 with an error set means failure (0
    // alone is a legal old value).
    let old = unsafe {
        SetLastError(0);
        SetWindowLongPtrW(hwnd(w), index, value)
    };
    // SAFETY: reads this thread's last error.
    if old == 0 && unsafe { GetLastError() } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn is_window(w: isize) -> bool {
    // SAFETY: `IsWindow` takes any handle.
    unsafe { IsWindow(hwnd(w)) != 0 }
}

/// How many direct children `parent` has (for tests).
pub fn child_count(parent: isize) -> usize {
    let mut n = 0;
    // SAFETY: `GetWindow` takes any handle and answers null at the end.
    let mut w = unsafe { GetWindow(hwnd(parent), GW_CHILD) };
    while !w.is_null() {
        n += 1;
        // SAFETY: as above.
        w = unsafe { GetWindow(w, GW_HWNDNEXT) };
    }
    n
}
