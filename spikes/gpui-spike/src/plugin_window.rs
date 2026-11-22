//! A plug-in's own editor in a native child window of a GPUI window (spec
//! §7 check 1). macOS: an `NSWindow` added with `addChildWindow:ordered:`,
//! so it moves and minimizes with its parent; the editor attaches to its
//! content view through `core_host::ParentView`.
use core_host::PluginEditor;

/// The instance's editor, or why there is none.
pub fn require_editor(
    editor: Option<&mut dyn PluginEditor>,
) -> Result<&mut dyn PluginEditor, String> {
    editor.ok_or_else(|| "the plug-in has no editor".to_owned())
}

#[cfg(target_os = "macos")]
pub use mac::EditorHost;

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::CString;

    use core_host::{ParentView, PluginInstance};
    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::require_editor;

    const TITLED: usize = 1;
    const CLOSABLE: usize = 2;
    const MINIATURIZABLE: usize = 4;
    const BUFFERED: usize = 2;
    const ABOVE: isize = 1;

    /// An open editor; closing (or dropping) it detaches the editor first,
    /// then removes and closes the child window.
    pub struct EditorHost {
        inst: Box<dyn PluginInstance>,
        parent: Retained<AnyObject>,
        child: Retained<AnyObject>,
        open: bool,
    }

    impl EditorHost {
        /// Opens `inst`'s editor in a child window of `parent` (main thread).
        pub fn open(
            parent: &impl HasWindowHandle,
            mut inst: Box<dyn PluginInstance>,
            title: &str,
        ) -> Result<EditorHost, String> {
            require_editor(inst.editor())?;
            let ns_view = match parent.window_handle().map_err(|e| e.to_string())?.as_raw() {
                RawWindowHandle::AppKit(h) => h.ns_view.as_ptr().cast::<AnyObject>(),
                other => return Err(format!("not an AppKit window: {other:?}")),
            };
            // SAFETY: AppKit calls on the main thread with live objects:
            // `ns_view` belongs to the open GPUI window; `child` is retained
            // here until `close`.
            unsafe {
                let parent: Retained<AnyObject> =
                    Retained::retain(msg_send![&*ns_view, window]).ok_or("view has no window")?;
                let cls = AnyClass::get(c"NSWindow").ok_or("no NSWindow class")?;
                let rect = CGRect {
                    origin: CGPoint { x: 200.0, y: 200.0 },
                    size: CGSize {
                        width: 400.0,
                        height: 300.0,
                    },
                };
                let a: Allocated<AnyObject> = msg_send![cls, alloc];
                let child: Retained<AnyObject> = msg_send![
                    a,
                    initWithContentRect: rect,
                    styleMask: TITLED | CLOSABLE | MINIATURIZABLE,
                    backing: BUFFERED,
                    defer: Bool::NO
                ];
                let _: () = msg_send![&child, setReleasedWhenClosed: Bool::NO];
                let t = CString::new(title).unwrap_or_default();
                let ns_cls = AnyClass::get(c"NSString").ok_or("no NSString")?;
                let ns_title: *mut AnyObject = msg_send![ns_cls, stringWithUTF8String: t.as_ptr()];
                let _: () = msg_send![&child, setTitle: ns_title];
                let content: *mut AnyObject = msg_send![&child, contentView];
                let editor = inst.editor().expect("checked above");
                let (w, h) = editor
                    .open(ParentView::new(content.cast()))
                    .map_err(|e| e.to_string())?;
                let size = CGSize {
                    width: w as f64,
                    height: h as f64,
                };
                let _: () = msg_send![&child, setContentSize: size];
                let _: () = msg_send![&parent, addChildWindow: &*child, ordered: ABOVE];
                let nil: *mut AnyObject = std::ptr::null_mut();
                let _: () = msg_send![&child, orderFront: nil];
                Ok(EditorHost {
                    inst,
                    parent,
                    child,
                    open: true,
                })
            }
        }

        pub fn close(mut self) {
            self.shut();
        }

        fn shut(&mut self) {
            if !self.open {
                return;
            }
            self.open = false;
            if let Some(e) = self.inst.editor() {
                e.close();
            }
            // SAFETY: main thread; both windows are retained by `self`.
            unsafe {
                let _: () = msg_send![&self.parent, removeChildWindow: &*self.child];
                let nil: *mut AnyObject = std::ptr::null_mut();
                let _: () = msg_send![&self.child, orderOut: nil];
                let _: () = msg_send![&self.child, close];
            }
        }
    }

    impl Drop for EditorHost {
        fn drop(&mut self) {
            self.shut();
        }
    }
}

/// Loads a plug-in for the spike's buttons: `"clap"` loads the bundled
/// Multi-Q CLAP from `VIZDAW_BUNDLED_PLUGINS`; `"au"` loads Apple's AUDelay.
pub fn load_for_spike(kind: &str) -> Result<Box<dyn core_host::PluginInstance>, String> {
    match kind {
        "clap" => {
            let dir = core_host::bundled::dir().ok_or("set VIZDAW_BUNDLED_PLUGINS")?;
            let path = dir.join(core_host::bundled::MULTIQ_CLAP_BUNDLE);
            core_host::clap::ClapInstance::load(&path, core_host::bundled::MULTIQ_CLAP_ID)
                .map(|i| Box::new(i) as Box<dyn core_host::PluginInstance>)
                .map_err(|e| e.to_string())
        }
        #[cfg(target_os = "macos")]
        "au" => platform_macos::au::load("aufx/dely/appl", 48_000.0, 512)
            .map(|i| Box::new(i) as Box<dyn core_host::PluginInstance>)
            .map_err(|e| e.to_string()),
        other => Err(format!("unknown plug-in kind {other}")),
    }
}
