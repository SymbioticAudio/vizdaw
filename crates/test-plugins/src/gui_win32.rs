//! The GUI kind's editor on Windows (CLAP `gui` embedded in Win32) and the
//! test VST3 view's Win32 variant (`vst3_view.rs`): a real child window
//! under the host's parent that fills itself with a colour whose hue turns
//! on a [`GUI_TIMER_MS`] `WM_TIMER`, and inverts on each click. It counts
//! its paints and clicks, read back as `PARAM_GUI_*` values (the VST3 view's
//! counters for the view). It is destroyed with the editor.
//!
//! Its window class is registered by this module (the plug-in's own
//! library) at each window and unregistered when the last one goes, so no
//! class outlives the library's code.
//!
//! [`win32_test_parent`] makes a hidden top-level window for host tests.

use crate::plugin::MainThread;
use crate::{
    BASE_SIZE, GUI_TIMER_MS, PARAM_GUI_CLICKS, PARAM_GUI_DRAWS, PARAM_GUI_HEIGHT, PARAM_GUI_OPEN,
    PARAM_GUI_PARENT, PARAM_GUI_SCALE, PARAM_GUI_WIDTH, PARAM_GUI_WINDOW,
};
use clack_extensions::gui::{GuiApiType, GuiConfiguration, GuiSize, Window};
use clack_plugin::prelude::PluginError;
use std::cell::Cell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetDC, HDC, InvalidateRect,
    PAINTSTRUCT, ReleaseDC,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleHandleExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_STYLE, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, KillTimer, RegisterClassW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, UnregisterClassW,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_PAINT, WM_TIMER, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_OVERLAPPED, WS_VISIBLE,
};

/// The editor window's class name.
const CLASS: &str = "VizDAWTestEditor";
/// Its `WM_TIMER` id.
const TIMER: usize = 1;
/// How far the hue turns per tick, in degrees.
const HUE_STEP: u32 = 6;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// What the window procedure keeps, behind `GWLP_USERDATA`.
struct Paint {
    hue: Cell<u32>,
    inverted: Cell<bool>,
    paints: Cell<u32>,
    clicks: Cell<u32>,
    /// Told the paints and clicks after each change.
    notify: fn(u32, u32),
}

impl Paint {
    fn changed(&self) {
        (self.notify)(self.paints.get(), self.clicks.get());
    }

    /// The colour now, as a `COLORREF` (`0x00BBGGRR`).
    fn colour(&self) -> u32 {
        let (r, g, b) = hue_rgb(self.hue.get());
        let c = u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16;
        if self.inverted.get() {
            !c & 0x00FF_FFFF
        } else {
            c
        }
    }

    /// Fills `hwnd`'s client area through `dc`; one paint.
    fn fill(&self, hwnd: HWND, dc: HDC) {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: a live window and device context of ours; the brush is
        // deleted after use.
        unsafe {
            GetClientRect(hwnd, &mut r);
            let brush = CreateSolidBrush(self.colour());
            FillRect(dc, &r, brush);
            DeleteObject(brush);
        }
        self.paints.set(self.paints.get() + 1);
        self.changed();
    }
}

/// A saturated colour at `hue` degrees: (r, g, b).
fn hue_rgb(hue: u32) -> (u8, u8, u8) {
    let h = hue % 360;
    let x = ((60 - (h % 120).abs_diff(60)) * 255 / 60) as u8;
    match h / 60 {
        0 => (255, x, 0),
        1 => (x, 255, 0),
        2 => (0, 255, x),
        3 => (0, x, 255),
        4 => (x, 0, 255),
        _ => (255, 0, x),
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: 0 until `Win32Child::create` sets its `Paint`, which outlives
    // the window (it is freed after `DestroyWindow`).
    let paint = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Paint).as_ref() };
    let Some(paint) = paint else {
        // SAFETY: the default procedure for what this one leaves.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        WM_TIMER if wparam == TIMER => {
            paint.hue.set((paint.hue.get() + HUE_STEP) % 360);
            // SAFETY: our own window.
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
            if style & WS_VISIBLE != 0 {
                // SAFETY: our own window; the context is released below.
                let dc = unsafe { GetDC(hwnd) };
                if !dc.is_null() {
                    paint.fill(hwnd, dc);
                    // SAFETY: the context `GetDC` gave for this window.
                    unsafe { ReleaseDC(hwnd, dc) };
                }
            }
            0
        }
        WM_PAINT => {
            // SAFETY: `ps` is ours; `EndPaint` closes what `BeginPaint`
            // opened.
            unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                if !dc.is_null() {
                    paint.fill(hwnd, dc);
                }
                EndPaint(hwnd, &ps);
            }
            0
        }
        // It fills all of itself: no erase, no flicker.
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN => {
            paint.inverted.set(!paint.inverted.get());
            paint.clicks.set(paint.clicks.get() + 1);
            paint.changed();
            // SAFETY: our own window.
            unsafe { InvalidateRect(hwnd, null(), 0) };
            0
        }
        // SAFETY: the default procedure for the rest.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// This library's own module (where the window procedure lives).
fn module() -> HINSTANCE {
    let mut m = null_mut();
    // SAFETY: an address inside this library names it; no reference is
    // added, as the library is loaded while its code runs.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            wndproc as *const () as *const u16,
            &mut m,
        )
    };
    m
}

/// A real Win32 child window (see the module docs).
pub(crate) struct Win32Child {
    hwnd: HWND,
    parent: isize,
    paint: *mut Paint,
}

impl Win32Child {
    /// Its window (hidden) under `parent`, `size` physical pixels; `notify`
    /// hears its paints and clicks.
    pub(crate) fn create(
        parent: isize,
        size: (u32, u32),
        notify: fn(u32, u32),
    ) -> Result<Win32Child, &'static str> {
        if parent == 0 {
            return Err("no parent");
        }
        let class = wide(CLASS);
        let module = module();
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        // SAFETY: a class of this library's procedure; the name outlives
        // the call. One already there (another window is open) is ours too.
        if unsafe { RegisterClassW(&wc) } == 0
            && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
        {
            return Err("the window class could not be registered");
        }
        let n = |v: u32| i32::try_from(v.max(1)).unwrap_or(i32::MAX);
        // SAFETY: the class registered above; `parent` is the host's
        // window (an invalid one fails the call).
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                n(size.0),
                n(size.1),
                parent as HWND,
                null_mut(),
                module,
                null(),
            )
        };
        if hwnd.is_null() {
            unregister_class();
            return Err("bad parent window");
        }
        let paint = Box::into_raw(Box::new(Paint {
            hue: Cell::new(0),
            inverted: Cell::new(false),
            paints: Cell::new(0),
            clicks: Cell::new(0),
            notify,
        }));
        // SAFETY: our new window; the `Paint` lives until after its
        // `DestroyWindow`; the timer goes with the window.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, paint as isize);
            SetTimer(hwnd, TIMER, GUI_TIMER_MS, None);
        }
        Ok(Win32Child {
            hwnd,
            parent,
            paint,
        })
    }

    pub(crate) fn window(&self) -> isize {
        self.hwnd as isize
    }

    pub(crate) fn parent(&self) -> isize {
        self.parent
    }

    fn paint(&self) -> &Paint {
        // SAFETY: ours until `drop`.
        unsafe { &*self.paint }
    }

    pub(crate) fn paints(&self) -> u32 {
        self.paint().paints.get()
    }

    pub(crate) fn clicks(&self) -> u32 {
        self.paint().clicks.get()
    }

    /// Shows or hides its window.
    pub(crate) fn show(&self, show: bool) {
        // SAFETY: our own window; the answer is its old visibility.
        unsafe { ShowWindow(self.hwnd, if show { SW_SHOWNA } else { SW_HIDE }) };
    }

    /// Takes `size` (physical pixels).
    pub(crate) fn resize(&self, size: (u32, u32)) {
        let n = |v: u32| i32::try_from(v.max(1)).unwrap_or(i32::MAX);
        // SAFETY: our own window.
        unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                0,
                0,
                n(size.0),
                n(size.1),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

impl Drop for Win32Child {
    /// Destroys its window (a no-op when its parent took it already), then
    /// frees what its procedure read.
    fn drop(&mut self) {
        // SAFETY: our own window, or a handle already gone (the calls
        // fail); the procedure is told no `Paint` before it is freed.
        unsafe {
            KillTimer(self.hwnd, TIMER);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.paint));
        }
        unregister_class();
    }
}

/// Unregisters the class; refused (and kept) while a window of it is open.
fn unregister_class() {
    let class = wide(CLASS);
    // SAFETY: our class name and module.
    unsafe { UnregisterClassW(class.as_ptr(), module()) };
}

/// A hidden top-level window to open editors in (host tests); the caller
/// destroys it.
pub fn win32_test_parent() -> isize {
    let class = wide("STATIC");
    // SAFETY: a system class and no parent: a plain hidden top-level
    // window.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            null(),
            WS_OVERLAPPED,
            100,
            100,
            800,
            600,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(
        !hwnd.is_null(),
        "no test window: {}",
        std::io::Error::last_os_error()
    );
    hwnd as isize
}

/// What the GUI kind's editor holds and has seen (main thread only).
pub struct Gui {
    created: bool,
    child: Option<Win32Child>,
    scale: f64,
    /// In physical pixels.
    size: (u32, u32),
}

impl Default for Gui {
    fn default() -> Gui {
        Gui {
            created: false,
            child: None,
            scale: 0.0,
            size: BASE_SIZE,
        }
    }
}

fn px(points: u32, scale: f64) -> u32 {
    (f64::from(points) * scale).round() as u32
}

fn embedded_win32(cfg: &GuiConfiguration) -> bool {
    !cfg.is_floating && cfg.api_type == GuiApiType::WIN32
}

impl MainThread<'_> {
    pub(crate) fn gui_readout(&self, id: u32) -> Option<f64> {
        let g = self.gui.borrow();
        let c = g.child.as_ref();
        Some(match id {
            PARAM_GUI_SCALE => g.scale,
            PARAM_GUI_WIDTH => f64::from(g.size.0),
            PARAM_GUI_HEIGHT => f64::from(g.size.1),
            PARAM_GUI_OPEN => f64::from(u8::from(g.created)),
            PARAM_GUI_WINDOW => c.map_or(0, Win32Child::window) as f64,
            PARAM_GUI_PARENT => c.map_or(0, Win32Child::parent) as f64,
            PARAM_GUI_DRAWS => f64::from(c.map_or(0, Win32Child::paints)),
            PARAM_GUI_CLICKS => f64::from(c.map_or(0, Win32Child::clicks)),
            _ => return None,
        })
    }

    pub(crate) fn gui_supported(&self, cfg: &GuiConfiguration) -> bool {
        embedded_win32(cfg)
    }

    pub(crate) fn gui_create(&self, cfg: &GuiConfiguration) -> Result<(), PluginError> {
        if !embedded_win32(cfg) {
            return Err(PluginError::Message("embedded Win32 only"));
        }
        *self.gui.borrow_mut() = Gui {
            created: true,
            ..Gui::default()
        };
        Ok(())
    }

    pub(crate) fn gui_destroy(&self) {
        // Destroys its window.
        *self.gui.borrow_mut() = Gui::default();
    }

    pub(crate) fn gui_set_scale(&self, scale: f64) -> Result<(), PluginError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(PluginError::Message("bad scale"));
        }
        let mut g = self.gui.borrow_mut();
        if g.child.is_some() {
            return Err(PluginError::Message("already parented"));
        }
        g.scale = scale;
        g.size = (px(BASE_SIZE.0, scale), px(BASE_SIZE.1, scale));
        Ok(())
    }

    pub(crate) fn gui_get_size(&self) -> Option<GuiSize> {
        let g = self.gui.borrow();
        Some(GuiSize {
            width: g.size.0,
            height: g.size.1,
        })
    }

    pub(crate) fn gui_set_parent(&self, window: Window) -> Result<(), PluginError> {
        let parent = window
            .as_win32_hwnd()
            .ok_or(PluginError::Message("not a Win32 window"))?;
        let mut g = self.gui.borrow_mut();
        if !g.created {
            return Err(PluginError::Message("not created"));
        }
        if g.child.is_some() {
            return Err(PluginError::Message("already parented"));
        }
        let child =
            Win32Child::create(parent as isize, g.size, |_, _| {}).map_err(PluginError::Message)?;
        g.child = Some(child);
        Ok(())
    }

    pub(crate) fn gui_show(&self, show: bool) -> Result<(), PluginError> {
        let g = self.gui.borrow();
        let c = g.child.as_ref().ok_or(PluginError::Message("no parent"))?;
        c.show(show);
        Ok(())
    }
}
