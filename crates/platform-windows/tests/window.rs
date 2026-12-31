//! The plug-in editor's container window: a hidden child of the plug-in
//! window, shown where the editor goes, parked under the message-only
//! window when its editor cannot detach yet, and destroyed.
#![cfg(windows)]

use platform_windows::window::{
    child_count, create_container, destroy_container, give_keyboard, hide_container,
    park_container, set_owner, set_resizable, show_container, take_keyboard,
};
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::MapWindowPoints;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GWL_STYLE, GWLP_HWNDPARENT, GetWindowLongPtrW, GetWindowRect,
    IsWindow, IsWindowVisible, SW_SHOW, ShowWindow, WS_MAXIMIZEBOX, WS_OVERLAPPED, WS_THICKFRAME,
    WS_VISIBLE,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// A hidden top-level window, as the plug-in window stands in for.
fn top_level() -> isize {
    let class = wide("STATIC");
    // SAFETY: a system class name and no parent: a plain top-level window.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            null(),
            WS_OVERLAPPED,
            100,
            100,
            640,
            480,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            null(),
        )
    };
    assert!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
    hwnd as isize
}

fn h(w: isize) -> HWND {
    w as HWND
}

/// Its own `WS_VISIBLE` (`IsWindowVisible` also asks the hidden parent).
fn shown(w: isize) -> bool {
    // SAFETY: a live window of this thread.
    let style = unsafe { GetWindowLongPtrW(h(w), GWL_STYLE) } as u32;
    style & WS_VISIBLE != 0
}

/// Its rectangle in `parent`'s client coordinates.
fn placed(w: isize, parent: isize) -> (i32, i32, i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: a live window and our own rect, then two points of it.
    unsafe {
        assert_ne!(GetWindowRect(h(w), &mut r), 0);
        MapWindowPoints(
            std::ptr::null_mut(),
            h(parent),
            (&mut r as *mut RECT).cast::<POINT>(),
            2,
        );
    }
    (r.left, r.top, r.right - r.left, r.bottom - r.top)
}

#[test]
fn a_container_lives_under_its_parent_and_goes() {
    let parent = top_level();
    let c = create_container(parent, 0, 40, 300, 200).unwrap();
    assert_eq!(child_count(parent), 1);
    // SAFETY: a live window.
    assert_eq!(unsafe { IsWindowVisible(h(c)) }, 0);
    assert!(!shown(c), "made hidden");

    show_container(c, 0, 40, 320, 180).unwrap();
    assert!(shown(c));
    assert_eq!(placed(c, parent), (0, 40, 320, 180));

    hide_container(c).unwrap();
    assert!(!shown(c));

    park_container(c).unwrap();
    assert_eq!(child_count(parent), 0, "parked away from its parent");
    assert!(!shown(c));
    // SAFETY: a live window.
    assert_ne!(unsafe { IsWindow(h(c)) }, 0, "alive while parked");

    destroy_container(c).unwrap();
    // SAFETY: `IsWindow` takes any handle.
    assert_eq!(unsafe { IsWindow(h(c)) }, 0);
    // SAFETY: our own window.
    unsafe { DestroyWindow(h(parent)) };
}

#[test]
fn a_destroyed_parent_takes_its_container_with_it() {
    let parent = top_level();
    let c = create_container(parent, 0, 40, 300, 200).unwrap();
    // SAFETY: our own window.
    unsafe { DestroyWindow(h(parent)) };
    // SAFETY: `IsWindow` takes any handle.
    assert_eq!(unsafe { IsWindow(h(c)) }, 0);
    assert!(destroy_container(c).is_err(), "already gone");
}

#[test]
fn resizable_toggles_the_frame_and_owner_sets_the_owner() {
    let top = top_level();
    let owner = top_level();
    let style = |w: isize| {
        // SAFETY: a live window of this thread.
        unsafe { GetWindowLongPtrW(h(w), GWL_STYLE) as u32 }
    };
    set_resizable(top, true).unwrap();
    assert_eq!(
        style(top) & (WS_THICKFRAME | WS_MAXIMIZEBOX),
        WS_THICKFRAME | WS_MAXIMIZEBOX
    );
    set_resizable(top, false).unwrap();
    assert_eq!(style(top) & (WS_THICKFRAME | WS_MAXIMIZEBOX), 0);

    set_owner(top, owner).unwrap();
    // SAFETY: a live window.
    assert_eq!(unsafe { GetWindowLongPtrW(h(top), GWLP_HWNDPARENT) }, owner);
    // SAFETY: our own windows.
    unsafe {
        DestroyWindow(h(top));
        DestroyWindow(h(owner));
    }
}

/// A menu of ours opens over an editor that has the keyboard: the window
/// around the container gets it.
#[test]
fn the_keyboard_moves_out_of_the_container() {
    let parent = top_level();
    // SAFETY: our own window; only a shown one can hold the keyboard.
    unsafe { ShowWindow(h(parent), SW_SHOW) };
    let c = create_container(parent, 0, 40, 300, 200).unwrap();
    show_container(c, 0, 40, 300, 200).unwrap();
    // The editor's window: another child, inside the container.
    let editor = create_container(c, 0, 0, 100, 100).unwrap();
    show_container(editor, 0, 0, 100, 100).unwrap();
    give_keyboard(c).unwrap();
    // SAFETY: reads this thread's focus.
    let focus = || unsafe { GetFocus() } as isize;
    assert_eq!(focus(), editor);
    take_keyboard(c).unwrap();
    assert_eq!(focus(), parent);
    // Outside the container it stays where it is.
    take_keyboard(c).unwrap();
    assert_eq!(focus(), parent);
    // SAFETY: our own window.
    unsafe { DestroyWindow(h(parent)) };
}
