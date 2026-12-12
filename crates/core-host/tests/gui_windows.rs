//! Real Win32 editors on Windows: the GUI test plug-in's CLAP editor and
//! the test VST3 view's Win32 variant make a child window under the parent
//! the host passes, fill it with a colour that turns on a `WM_TIMER`, and
//! count their paints and clicks. The tests pump the run loop and the
//! thread's messages as the app's main loop does, and check the window
//! tree.
#![cfg(windows)]

use core_host::{ParentView, PluginInstance, run_loop_pump};
use core_model::mixer::ParamId;
use platform_windows::window::child_count;
use std::ffi::c_void;
use std::time::{Duration, Instant};
use test_plugins::{
    BASE_SIZE, PARAM_GUI_CLICKS, PARAM_GUI_DRAWS, PARAM_GUI_OPEN, PARAM_GUI_PARENT,
    PARAM_GUI_WINDOW, VST3_VIEW_ID, vst3_view_flags, win32_test_parent,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, IsWindow, MSG, PM_REMOVE, PeekMessageW, SendMessageW,
    TranslateMessage, WM_LBUTTONDOWN,
};

mod common;

use common::vst3::{load_vst3, private};

const GUI: &str = "vizdaw.test.gui";

/// How long the editor gets to paint.
const WAIT: Duration = Duration::from_secs(5);

fn as_parent(w: isize) -> ParentView {
    // SAFETY: the window lives until the test destroys it, after the
    // editor is closed.
    unsafe { ParentView::new(w as *mut c_void) }
}

fn read(p: &mut dyn PluginInstance, id: u32) -> f64 {
    p.param_value(ParamId(u64::from(id))).unwrap()
}

/// One pass of the app's main loop: the thread's queued messages (the
/// editor's `WM_TIMER` and `WM_PAINT` among them), then the plug-ins' run
/// loop.
fn pump() {
    // SAFETY: `msg` is ours; messages of this thread's windows are
    // dispatched to their own window procedures.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    run_loop_pump();
    std::thread::sleep(Duration::from_millis(2));
}

/// Pumps for 100 ms, then until `done` holds (true) or [`WAIT`] passes.
fn pump_until(mut done: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(100) {
        pump();
    }
    while t.elapsed() < WAIT {
        if done() {
            return true;
        }
        pump();
    }
    done()
}

fn click(w: isize) {
    // SAFETY: a live window of this thread; a click at (10, 10).
    unsafe { SendMessageW(w as HWND, WM_LBUTTONDOWN, 0, (10 << 16) | 10) };
}

fn alive(w: isize) -> bool {
    // SAFETY: `IsWindow` takes any handle.
    unsafe { IsWindow(w as HWND) != 0 }
}

fn destroy(w: isize) {
    // SAFETY: the test's own window, its editor closed.
    unsafe { DestroyWindow(w as HWND) };
}

#[test]
fn the_clap_gui_kind_draws_a_child_window_under_the_parent() {
    let parent = win32_test_parent();
    let mut b = common::load(GUI);
    let p = b.as_mut();
    let ed = p
        .editor()
        .expect("the GUI kind has a Win32 editor on Windows");
    ed.set_scale(1.0);
    assert_eq!(ed.open(as_parent(parent)).unwrap(), BASE_SIZE);
    assert_eq!(read(p, PARAM_GUI_OPEN), 1.0);
    assert_eq!(child_count(parent), 1, "its window is the parent's child");
    assert_eq!(read(p, PARAM_GUI_PARENT), parent as f64);
    let child = read(p, PARAM_GUI_WINDOW) as isize;
    assert!(alive(child));
    assert!(
        pump_until(|| read(p, PARAM_GUI_DRAWS) > 0.0),
        "it paints on its timer"
    );
    click(child);
    assert_eq!(read(p, PARAM_GUI_CLICKS), 1.0);
    p.editor().unwrap().close();
    assert_eq!(read(p, PARAM_GUI_OPEN), 0.0);
    assert_eq!(child_count(parent), 0, "its window went with the editor");
    assert!(!alive(child));
    destroy(parent);
}

#[test]
fn the_vst3_gui_view_draws_a_child_window_under_the_parent() {
    let parent = win32_test_parent();
    let pv = private();
    pv.probe.set_view(vst3_view_flags::WIN32, (0, 0));
    let mut b = load_vst3(&pv.path, VST3_VIEW_ID);
    let p = b.as_mut();
    let ed = p.editor().expect("Test View has an editor");
    ed.set_scale(1.0);
    assert_eq!(ed.open(as_parent(parent)).unwrap(), BASE_SIZE);
    assert_eq!(child_count(parent), 1, "its window is the parent's child");
    let child = pv.probe.view().x_window as isize;
    assert!(alive(child));
    assert!(
        pump_until(|| pv.probe.view().draws > 0),
        "it paints on its timer"
    );
    click(child);
    assert_eq!(pv.probe.view().clicks, 1);
    p.editor().unwrap().close();
    assert_eq!(child_count(parent), 0, "its window went with the view");
    assert!(!alive(child));
    destroy(parent);
}
