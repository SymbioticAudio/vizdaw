//! The macOS editor host: a plain container `NSView` we allocate, shown in
//! the plug-in window through a [`gpui::NativeView`] element sized to the
//! editor's points. The plug-in attaches its own view inside the container,
//! never into GPUI's view: GPUI owns the `NativeView`'s frame, and the
//! container must outlive the window for a close that meets `Busy`.
//! GPUI lays the container out from 0×0 to the editor's size after the
//! plug-in's view attaches, so the container never resizes that view
//! ([`platform_macos::editor::container`], B-019).
//!
//! The editor has the keyboard while it is open (B-018): the window gives
//! the `NativeView` GPUI's focus after each open, then makes the
//! plug-in's own top view first responder ([`EditorHost::give_keyboard`]),
//! as a plug-in that closes its menus when it loses the keyboard needs.
//! Plain keys go to the plug-in, and ⌘-keys are offered to it as key
//! equivalents before the menu (README "In a plugin window plain keys go
//! to the plugin"). One action is reserved on the `NativeView`:
//! `CloseWindow`, so ⌘W closes the window whatever the plug-in does with
//! keys.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use block2::RcBlock;
use gpui::{App, NativeView, Window};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplication, NSMenu, NSMenuDidBeginTrackingNotification, NSMenuDidEndTrackingNotification,
    NSResponder, NSView, NSWindow, NSWindowDidBecomeKeyNotification,
    NSWindowDidResignKeyNotification, NSWindowStyleMask,
};
use objc2_foundation::{NSNotification, NSNotificationCenter};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::HostError;
use super::trace::FocusFacts;
use crate::menus::CloseWindow;

/// An open plug-in window's container view.
pub struct EditorHost {
    /// `None` only for the test platform's stand-in (`test-support`).
    container: Option<Retained<NSView>>,
    /// GPUI's hold on the container; dropping it takes the container out
    /// of the window.
    native: Option<NativeView>,
}

/// A container whose editor could not detach yet (`Busy`): out of every
/// window, alive until the retried close succeeds.
pub struct Parked {
    _container: Option<Retained<NSView>>,
}

/// The `NSView` GPUI draws into; the test platform has none.
fn gpui_view(window: &Window) -> Result<NonNull<c_void>, HostError> {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::AppKit(h)) => Ok(h.ns_view),
        Ok(_) => Err(HostError::Failed("not an AppKit window".into())),
        Err(_) => Err(HostError::Unsupported),
    }
}

impl EditorHost {
    /// A container in `window` (main thread only).
    pub fn create(window: &mut Window, cx: &mut App) -> Result<EditorHost, HostError> {
        match gpui_view(window) {
            Ok(_) => {}
            #[cfg(feature = "test-support")]
            Err(HostError::Unsupported) => return Self::stand_in(window, cx),
            Err(e) => return Err(e),
        }
        let container = platform_macos::editor::container()
            .ok_or_else(|| HostError::Failed("not on the main thread".into()))?
            .downcast::<NSView>()
            .map_err(|_| HostError::Failed("the container is not a view".into()))?;
        let ptr = NonNull::from(&*container).cast::<c_void>();
        // SAFETY: `container` is a live `NSView` in no view hierarchy; it is
        // retained by `self` for as long as GPUI shows it, and nothing but
        // GPUI sets its frame, visibility or superview.
        let native = unsafe { NativeView::new(ptr, window, cx) }
            .map_err(|e| HostError::Failed(e.to_string()))?;
        native.reserve_action::<CloseWindow>();
        Ok(EditorHost {
            container: Some(container),
            native: Some(native),
        })
    }

    /// The test platform's host (`test-support` only): GPUI's window there
    /// has no AppKit handle, so there is no container, only a `NativeView`
    /// GPUI can focus. The editor opens with parent 0, which the scripted
    /// session takes.
    #[cfg(feature = "test-support")]
    fn stand_in(window: &mut Window, cx: &mut App) -> Result<EditorHost, HostError> {
        // SAFETY: reached only when the window has no AppKit handle, which
        // on macOS is GPUI's test platform (a real window always has one);
        // the test platform's `attach_native_view` counts the view and
        // never reads the pointer.
        let native = unsafe { NativeView::new(NonNull::dangling(), window, cx) }
            .map_err(|e| HostError::Failed(e.to_string()))?;
        native.reserve_action::<CloseWindow>();
        Ok(EditorHost {
            container: None,
            native: Some(native),
        })
    }

    /// The address the plug-in's view attaches to (0 for the stand-in).
    pub fn parent(&self) -> u64 {
        self.container
            .as_ref()
            .map_or(0, |c| Retained::as_ptr(c) as usize as u64)
    }

    /// The element that shows the container.
    pub fn native_view(&self) -> Option<&NativeView> {
        self.native.as_ref()
    }

    /// The editor's area: GPUI's layout sizes the container (the element
    /// is drawn at the editor's points), so nothing to do here.
    pub fn show(&self, _window: &Window, _header: f64, _editor: (f64, f64)) {}

    /// No editor is open: GPUI hides a `NativeView` it does not paint, and
    /// the view paints it only for an open editor, so nothing to do here.
    pub fn hide(&self) {}

    /// Our menus are drawn over the container, so it never hides for one:
    /// nothing to do here.
    pub fn take_keyboard(&self) {}

    /// The editor could not detach: the container leaves the window and
    /// stays alive.
    pub fn park(mut self) -> Parked {
        self.native = None;
        Parked {
            _container: self.container,
        }
    }

    /// The editor is closed: the container goes.
    pub fn destroy(self) {}

    /// Makes the plug-in's own top view (the container's first subview)
    /// first responder, once GPUI's focus is on the `NativeView` (GPUI
    /// refuses a native view the keyboard otherwise). Main thread only.
    ///
    /// False only while GPUI has not shown the container yet: GPUI would
    /// take first responder back from a hidden view, so the caller tries
    /// again after a frame. Nothing changes, and the answer is true, with
    /// no container or no subview, when first responder is inside the
    /// editor already (the plug-in chose it), or when the view refuses
    /// first responder (AppKit would give it to the window instead). The
    /// view is retained for this call only.
    pub fn give_keyboard(&self, window: &Window) -> bool {
        let Some(container) = self.container.as_ref() else {
            return true;
        };
        if MainThreadMarker::new().is_none() {
            return true;
        }
        let Ok(view) = gpui_view(window) else {
            return true;
        };
        // SAFETY: GPUI's own live view of this window, on the main thread.
        let view = unsafe { view.cast::<NSView>().as_ref() };
        let Some(w) = view.window() else {
            return true;
        };
        if container.window().is_none() || container.isHiddenOrHasHiddenAncestor() {
            return false;
        }
        let Some(top) = container.subviews().firstObject() else {
            return true;
        };
        let inside = w.firstResponder().is_some_and(|r| {
            let obj: &AnyObject = r.as_ref();
            obj.downcast_ref::<NSView>()
                .is_some_and(|v| !same(obj, container) && v.isDescendantOf(container))
        });
        if inside || !top.acceptsFirstResponder() {
            return true;
        }
        let responder: &NSResponder = &top;
        w.makeFirstResponder(Some(responder));
        true
    }

    /// What AppKit says about this window's focus, for the trace: key
    /// window, first responder (against the container and GPUI's view),
    /// child windows, the application's key window and whether it is
    /// active. Main thread only; plug-in objects are read, never kept.
    pub(crate) fn focus_facts(&self, window: &Window) -> Option<FocusFacts> {
        let mtm = MainThreadMarker::new()?;
        let container = self.container.as_ref()?;
        let view = gpui_view(window).ok()?;
        // SAFETY: GPUI's own live view of this window, on the main thread.
        let view = unsafe { view.cast::<NSView>().as_ref() };
        let w = view.window()?;
        let first_responder = match w.firstResponder() {
            None => "none".to_owned(),
            Some(r) => {
                let obj: &AnyObject = r.as_ref();
                if same(obj, container) {
                    "container".to_owned()
                } else if same(obj, view) {
                    "gpui".to_owned()
                } else if same(obj, &w) {
                    "window".to_owned()
                } else if obj
                    .downcast_ref::<NSView>()
                    .is_some_and(|v| v.isDescendantOf(container))
                {
                    format!("editor:{}", class_name(obj))
                } else {
                    format!("other:{}", class_name(obj))
                }
            }
        };
        let app = NSApplication::sharedApplication(mtm);
        let key_window = match app.keyWindow() {
            None => "none".to_owned(),
            Some(k) if same(k.as_ref(), &w) => "self".to_owned(),
            Some(k) => {
                let is_child = k.parentWindow().is_some_and(|p| same(p.as_ref(), &w));
                let class = class_name(k.as_ref());
                if is_child {
                    format!("child:{class}")
                } else {
                    format!("other:{class}")
                }
            }
        };
        Some(FocusFacts {
            key: w.isKeyWindow(),
            first_responder,
            children: w.childWindows().map_or(0, |c| c.count()),
            key_window,
            app_active: app.isActive(),
        })
    }

    /// The container's first subview, for the trace's "view health" line
    /// (B-019): its address, class, frame, whether it or an ancestor is
    /// hidden, whether it is in a window, its layer's class and the
    /// container's own size. Main thread only.
    pub(crate) fn describe_view(&self) -> Option<String> {
        MainThreadMarker::new()?;
        let c = self.container.as_ref()?;
        let yes_no = |b: bool| if b { "yes" } else { "no" };
        let subviews = c.subviews();
        let cf = c.frame();
        // Sizes are in points (AppKit's), not pixels: the window's scale is
        // given so the two can be told apart.
        let scale = c.window().map_or_else(
            || "none".to_owned(),
            |w| format!("{}", w.backingScaleFactor()),
        );
        let container = format!(
            "container-pt={}x{}@{},{} container-hidden={} container-in-window={} scale={scale}",
            cf.size.width,
            cf.size.height,
            cf.origin.x,
            cf.origin.y,
            yes_no(c.isHidden()),
            yes_no(c.window().is_some()),
        );
        let Some(v) = subviews.firstObject() else {
            return Some(format!("view none subviews=0 {container}"));
        };
        let f = v.frame();
        let layer: Option<Retained<AnyObject>> = unsafe { objc2::msg_send![&*v, layer] };
        Some(format!(
            "view=0x{:x} class={} frame-pt={}x{}@{},{} hidden={} hidden-ancestor={} in-window={} \
             alpha={} layer={} subviews={} {container}",
            Retained::as_ptr(&v) as usize,
            class_name(v.as_ref()),
            f.size.width,
            f.size.height,
            f.origin.x,
            f.origin.y,
            yes_no(v.isHidden()),
            yes_no(v.isHiddenOrHasHiddenAncestor()),
            yes_no(v.window().is_some()),
            v.alphaValue(),
            layer.map_or_else(|| "none".to_owned(), |l| class_name(&l)),
            subviews.count(),
        ))
    }
}

fn same(a: &AnyObject, b: &AnyObject) -> bool {
    std::ptr::eq(a, b)
}

fn class_name(o: &AnyObject) -> String {
    o.class().name().to_string_lossy().into_owned()
}

/// The addresses of the open plug-in windows' `NSWindow`s and their slots,
/// kept only while the trace is on (the trace's "ours=" answer).
static TRACED_WINDOWS: Mutex<Vec<(usize, u64)>> = Mutex::new(Vec::new());

/// Notes `window` as plug-in slot `slot`'s, for the trace's app-wide key
/// window lines. An address only: nothing of the window is kept.
pub(crate) fn note_window(window: &Window, slot: u64) {
    let Ok(view) = gpui_view(window) else {
        return;
    };
    // SAFETY: GPUI's own live view of this window.
    let view = unsafe { view.cast::<NSView>().as_ref() };
    if let Some(w) = view.window() {
        let addr = Retained::as_ptr(&w) as usize;
        TRACED_WINDOWS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((addr, slot));
    }
}

/// Forgets slot `slot`'s window.
pub(crate) fn forget_window(slot: u64) {
    TRACED_WINDOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|(_, s)| *s != slot);
}

/// Who owns the window at `addr`, for the trace.
fn ours(addr: usize, class: &str) -> String {
    let slot = TRACED_WINDOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(a, _)| *a == addr)
        .map(|(_, s)| *s);
    match slot {
        Some(s) => format!("plug-in slot {s}"),
        None if class.starts_with("GPUI") => "document".to_owned(),
        None => "no".to_owned(),
    }
}

/// "Class title=... ours=... parent=..." for the window a key-window
/// notice names.
fn window_facts(note: &NSNotification) -> Option<String> {
    let obj = note.object()?;
    let w: &NSWindow = obj.downcast_ref()?;
    let addr = std::ptr::from_ref(w) as usize;
    let class = class_name(w.as_ref());
    let parent = w
        .parentWindow()
        .map_or_else(|| "none".to_owned(), |p| class_name(p.as_ref()));
    Some(format!(
        "{class} title={:?} ours={} parent={parent}",
        w.title().to_string(),
        ours(addr, &class),
    ))
}

/// Installs, once and only when the trace is on, the app-wide observers
/// the trace's "app" lines come from: a window becoming or resigning key,
/// a menu beginning or ending tracking. The blocks run on the posting
/// (main) thread, write a line and keep nothing; they live as long as the
/// process, as the trace cannot be switched off.
pub(crate) fn watch_app_focus() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if !core_host::trace::enabled() || MainThreadMarker::new().is_none() {
        return;
    }
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let center = NSNotificationCenter::defaultCenter();
    let add = |name: &'static objc2_foundation::NSNotificationName, say: fn(&NSNotification)| {
        let block = RcBlock::new(move |note: NonNull<NSNotification>| {
            // SAFETY: AppKit passes a live notification for the call.
            say(unsafe { note.as_ref() });
        });
        // SAFETY: the block holds nothing and runs on the posting thread,
        // the main one. The observer token is leaked on purpose.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        std::mem::forget(token);
    };
    add(unsafe { NSWindowDidBecomeKeyNotification }, |n| {
        core_host::plugin_trace!(
            "window",
            "app key-window {}",
            window_facts(n).unwrap_or_default()
        );
    });
    add(unsafe { NSWindowDidResignKeyNotification }, |n| {
        core_host::plugin_trace!(
            "window",
            "app resign-key {}",
            window_facts(n).unwrap_or_default()
        );
    });
    add(unsafe { NSMenuDidBeginTrackingNotification }, |n| {
        let title = n
            .object()
            .and_then(|o| o.downcast_ref::<NSMenu>().map(|m| m.title().to_string()))
            .unwrap_or_default();
        core_host::plugin_trace!("window", "app menu begin title={title:?}");
    });
    add(unsafe { NSMenuDidEndTrackingNotification }, |_| {
        core_host::plugin_trace!("window", "app menu end");
    });
}

impl Parked {
    /// The retried close succeeded: the container goes.
    pub fn destroy(self) {}
}

/// Lets the user resize `window` only while `resizable` (the window's
/// style mask; GPUI sets it only at open).
pub fn set_resizable(window: &Window, resizable: bool, _content: (f64, f64)) {
    let Ok(view) = gpui_view(window) else {
        return;
    };
    let Some(_mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: GPUI's own live view of this window, on the main thread.
    let view = unsafe { view.cast::<NSView>().as_ref() };
    let Some(w) = view.window() else {
        return;
    };
    let mut mask = w.styleMask();
    mask.set(NSWindowStyleMask::Resizable, resizable);
    if mask != w.styleMask() {
        w.setStyleMask(mask);
    }
}

/// Linux only (ruling D1: macOS editor windows are free standalone
/// windows, which can go behind their document's window).
pub fn window_id(_window: &Window) -> Option<u64> {
    None
}

/// Linux only (ruling D1).
pub fn set_transient_for(_window: &Window, _owner: u64) {}
