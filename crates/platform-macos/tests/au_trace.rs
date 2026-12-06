//! The plug-in trace in the AU layer (plan b018 Task 1), against the
//! system's distortion unit: the host's writes, a state save and load, a
//! preset load, a parameter notice from the unit's "UI" and how it was
//! taken, and the editor's opens and closes. Its own process (the trace is process-wide),
//! with its own `main` on the process main thread, as AppKit requires for
//! the editor (bare `NSView`, no window, as `au_editor.rs` does).

#[cfg(target_os = "macos")]
fn main() {
    the_au_layer_traces_writes_notices_and_the_editor();
    println!("au_trace: ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn the_au_layer_traces_writes_notices_and_the_editor() {
    use core_host::{ParamEvent, ParentView, PluginInstance};
    use core_model::mixer::ParamId;
    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use platform_macos::au;
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Logs/VizDAW/plugin-trace.log");
    core_host::trace::start(&path, "VizDAW test").unwrap();

    let mut d = au::load("aufx/dist/appl", 48_000.0, 512).unwrap();
    d.set_trace_slot(7);
    d.set_params(&[(ParamId(0), 0.3)]).unwrap();
    let bytes = d.save_state().unwrap();
    d.load_state(&bytes).unwrap();
    d.load_preset(1).unwrap();
    d.simulate_ui_gesture(ParamId(0), 0.6);
    let until = Instant::now() + Duration::from_millis(300);
    let mut seen = Vec::new();
    while Instant::now() < until {
        seen.extend(d.gestures());
        let got = seen
            .iter()
            .any(|e| matches!(e, ParamEvent::Value(ParamId(0), v) if (v - 0.6).abs() < 1e-6));
        if got {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    d.idle();

    // The editor, on a bare view standing in for the window's.
    let cls = AnyClass::get(c"NSView").unwrap();
    let frame = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: 800.0,
            height: 600.0,
        },
    };
    // SAFETY: an NSView made on the main thread.
    let parent: Retained<AnyObject> = unsafe {
        let a: Allocated<AnyObject> = msg_send![cls, alloc];
        msg_send![a, initWithFrame: frame]
    };
    let raw = Retained::as_ptr(&parent).cast_mut().cast();
    // SAFETY: `parent` lives until the end of this function, after the
    // editor closed.
    let view = unsafe { ParentView::new(raw) };
    // Opened twice. The unit makes a fresh view per open, and the pool
    // drained after each close frees the old one, so the second view may
    // get the first one's address: it is still not the same view.
    for _ in 0..2 {
        objc2::rc::autoreleasepool(|_| {
            d.editor().unwrap().open(view).unwrap();
            d.editor().unwrap().close();
        });
    }

    let text = std::fs::read_to_string(&path).unwrap();
    let has = |want: &str| text.lines().any(|l| l.contains(want));
    for want in [
        "au slot=7 write params=[0=0.3]",
        "au slot=7 read ClassInfo bytes=",
        "au slot=7 write PresentPreset number=",
        "au slot=7 notice param id=0 value=0.6 kind=value",
        "au slot=7 param id=0 value=0.6 taken-as=user",
        "au slot=7 editor open kind=",
    ] {
        assert!(has(want), "no line with {want:?} in:\n{text}");
    }
    assert!(
        text.lines()
            .any(|l| l.contains("au slot=7 write ClassInfo bytes=") && l.ends_with(" result=ok")),
        "no ClassInfo write with result=ok in:\n{text}"
    );
    // Each open line names the view its close line names. Neither open is
    // the earlier view: the first has none, and the second view is a new
    // one (the first was freed), even at a reused address.
    let opens: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("au slot=7 editor open kind="))
        .collect();
    assert_eq!(opens.len(), 2, "{text}");
    let mut addrs = Vec::new();
    for open in &opens {
        assert!(open.ends_with(" same-view-as-last=no"), "{open}");
        let addr = open
            .split(' ')
            .find_map(|w| w.strip_prefix("view=0x"))
            .unwrap();
        assert!(
            has(&format!("au slot=7 editor close view=0x{addr}")),
            "no close of view 0x{addr} in:\n{text}"
        );
        addrs.push(addr);
    }
    println!(
        "au_trace: second view {} the first one's address",
        if addrs[0] == addrs[1] {
            "reused"
        } else {
            "did not reuse"
        }
    );
}
