//! The container view a plug-in window shows a plug-in's editor in (spec
//! §9), for every format's editor on macOS: the window makes one per open
//! window, and the plug-in attaches its own view inside it.

use objc2::MainThreadMarker;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};

/// A new, empty container `NSView`: 0×0 and in no window until the plug-in
/// window lays it out. `None` off the main thread.
///
/// It never resizes its subviews. The plug-in's view attaches while the
/// container is still 0×0, and GPUI then sets the container's frame to
/// the editor's size. A container that autoresized its subviews would
/// grow a view with flexible width and height by that whole change, to
/// twice its own size, with its content partly out of sight. A plug-in
/// that can be resized sets its own view's size when it is asked to.
pub fn container() -> Option<Retained<AnyObject>> {
    MainThreadMarker::new()?;
    let cls = AnyClass::get(c"NSView")?;
    // SAFETY: `+new` of NSView, on the main thread, returns an owned view;
    // `setAutoresizesSubviews:` of a live view.
    let view: Retained<AnyObject> = unsafe {
        let view: Retained<AnyObject> = msg_send![cls, new];
        let _: () = msg_send![&view, setAutoresizesSubviews: false];
        view
    };
    Some(view)
}
