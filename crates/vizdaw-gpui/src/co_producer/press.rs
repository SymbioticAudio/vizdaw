//! What pressed a button on the approval sheet (slice 10l Task 8; Swift
//! `CoProducerApproval.currentPress`, `M/CoProducerApproval.swift:76-99`).
//! The sheet reads it through a [`PressSource`], a `Global`, so a test can
//! answer for the platform; [`LivePress`] is the platform's own.
//!
//! macOS reads AppKit's current event during the click: its type, key
//! code, whether its window is this GPUI window's `NSWindow`, the process
//! that posted it (`kCGEventSourceUnixProcessID`) and its age against
//! `NSProcessInfo.systemUptime`, exactly as Swift did, so a click another
//! program posts is refused.
//!
//! Linux gap (owner, slice 10l): GPUI's X11 events do not say who sent
//! them, so there a click posted by another program (XTEST, `xdotool`)
//! cannot be told from the composer's. [`LivePress`] there reports a
//! left-mouse-up in the sheet's window from this process, age 0. The
//! check is a backstop only, as Swift's was (a program allowed to drive
//! the computer can press Allow); the control channel's own clicks are
//! still refused on both.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, Global, Window};
use vizdaw_app::co_producer::approval::{PressFacts, PressKind};

/// Reads the press now: the event that is pressing a button of the sheet
/// in `window`.
pub trait PressSource {
    fn press(&self, window: &Window, cx: &App) -> PressFacts;
}

/// The app's press source; [`LivePress`] when none is set.
pub struct PressGlobal(pub Rc<dyn PressSource>);

impl Global for PressGlobal {}

/// Makes `source` the app's press source (tests).
pub fn set_press_source(source: Rc<dyn PressSource>, cx: &mut App) {
    cx.set_global(PressGlobal(source));
}

/// The press now, from the app's source.
pub fn current(window: &Window, cx: &App) -> PressFacts {
    match cx.try_global::<PressGlobal>() {
        Some(g) => g.0.press(window, cx),
        None => LivePress.press(window, cx),
    }
}

/// The platform's press check.
pub struct LivePress;

impl PressSource for LivePress {
    fn press(&self, window: &Window, _: &App) -> PressFacts {
        // A click the control channel delivers is never the composer's, on
        // either platform: no event.
        if crate::control::is_channel_click() {
            return no_event();
        }
        live(window)
    }
}

/// No event: an accessibility or channel press, which is never real.
fn no_event() -> PressFacts {
    PressFacts {
        kind: None,
        key_code: None,
        in_sheet_window: false,
        source_pid: -1,
        own_pid: i64::from(std::process::id()),
        age: f64::INFINITY,
    }
}

#[cfg(target_os = "linux")]
fn live(_: &Window) -> PressFacts {
    // The Linux gap, above: no sender is known, so the event counts as
    // this process's own, in the sheet's window, just now.
    let own = i64::from(std::process::id());
    PressFacts {
        kind: Some(PressKind::LeftMouseUp),
        key_code: None,
        in_sheet_window: true,
        source_pid: own,
        own_pid: own,
        age: 0.0,
    }
}

#[cfg(target_os = "macos")]
fn live(window: &Window) -> PressFacts {
    use std::ptr::NonNull;

    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEventType, NSView};
    use objc2_core_graphics::{CGEvent, CGEventField};
    use objc2_foundation::NSProcessInfo;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// `kCGEventSourceUnixProcessID`.
    const SOURCE_UNIX_PROCESS_ID: CGEventField = CGEventField(41);

    let Some(mtm) = MainThreadMarker::new() else {
        return no_event();
    };
    let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else {
        return no_event();
    };
    let kind = match event.r#type() {
        NSEventType::LeftMouseUp => PressKind::LeftMouseUp,
        NSEventType::KeyDown => PressKind::KeyDown,
        NSEventType::KeyUp => PressKind::KeyUp,
        _ => PressKind::Other,
    };
    let key_code = matches!(kind, PressKind::KeyDown | PressKind::KeyUp).then(|| event.keyCode());
    // The sheet's own `NSWindow`: the window of the view GPUI draws in.
    let sheet_window = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::AppKit(h)) => {
            let view: NonNull<NSView> = h.ns_view.cast();
            // SAFETY: GPUI's handle is its live `NSView`, on the main thread.
            unsafe { view.as_ref() }.window()
        }
        _ => None,
    };
    let in_sheet_window = match (event.window(mtm), sheet_window) {
        (Some(a), Some(b)) => std::ptr::eq(&*a, &*b),
        _ => false,
    };
    let source_pid = event.CGEvent().map_or(-1, |e| {
        CGEvent::integer_value_field(Some(&e), SOURCE_UNIX_PROCESS_ID)
    });
    let age = NSProcessInfo::processInfo().systemUptime() - event.timestamp();
    PressFacts {
        kind: Some(kind),
        key_code,
        in_sheet_window,
        source_pid,
        own_pid: i64::from(std::process::id()),
        age,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn live(_: &Window) -> PressFacts {
    no_event()
}

/// A press source a test sets: it answers with the facts it holds, and
/// counts its reads.
pub struct FakePress {
    facts: RefCell<PressFacts>,
    reads: std::cell::Cell<usize>,
}

impl FakePress {
    /// Answers `facts` until [`FakePress::set`].
    pub fn new(facts: PressFacts) -> Self {
        FakePress {
            facts: RefCell::new(facts),
            reads: std::cell::Cell::new(0),
        }
    }

    /// A fresh left-mouse-up in the sheet's window from the window
    /// server (pid 0): the composer's own click.
    pub fn real() -> PressFacts {
        PressFacts {
            kind: Some(PressKind::LeftMouseUp),
            key_code: None,
            in_sheet_window: true,
            source_pid: 0,
            own_pid: i64::from(std::process::id()),
            age: 0.0,
        }
    }

    /// No event: an accessibility press.
    pub fn none() -> PressFacts {
        no_event()
    }

    pub fn set(&self, facts: PressFacts) {
        *self.facts.borrow_mut() = facts;
    }

    /// How many presses were read.
    pub fn reads(&self) -> usize {
        self.reads.get()
    }
}

impl PressSource for FakePress {
    fn press(&self, _: &Window, _: &App) -> PressFacts {
        self.reads.set(self.reads.get() + 1);
        *self.facts.borrow()
    }
}
