//! The plug-in window trace through GPUI's test platform with the scripted
//! session (plan b018 Task 2): opens, closes and GPUI focus reach the
//! trace file. The test platform has no native window, so no first
//! responder or view health is read.

mod mixer_support;

use std::time::Duration;

use gpui::{TestAppContext, VisualTestContext};
use mixer_support::{Setup, setup};
use vizdaw_app::testing::{FakeSession, mixer_fake, slot_row};
use vizdaw_ffi::{EditorSize, VizError};
use vizdaw_gpui::plugin_windows::{self, Subject};

/// Insert Gain (10) on the Synth strip, whose editor is 300 x 200 and fixed.
fn fake() -> FakeSession {
    let f = mixer_fake();
    f.edit_mixer(|m| m.strips[0].inserts = vec![slot_row(10, "Gain")]);
    f.set_editor(
        10,
        Some(EditorSize {
            width: 300,
            height: 200,
            resizable: false,
        }),
    );
    f
}

fn busy() -> VizError {
    VizError::Busy {
        message: "busy".into(),
    }
}

fn show(s: &mut Setup, slot: u64) -> Option<gpui::AnyWindowHandle> {
    let doc = s.doc();
    let h =
        s.cx.update(|_, cx| plugin_windows::show_plugin_window(doc, slot, cx));
    s.cx.run_until_parked();
    h
}

fn tick(s: &mut Setup) {
    for _ in 0..4 {
        s.cx.executor().advance_clock(Duration::from_millis(300));
        s.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_window_trace_records_open_focus_and_close(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plugin-trace.log");
    core_host::trace::start(&path, "VizDAW test").unwrap();
    let mut s = setup(cx, fake());
    let h = show(&mut s, 10).unwrap();
    tick(&mut s);
    let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
    assert!(!pcx.simulate_close());
    pcx.run_until_parked();
    assert!(show(&mut s, 10).is_some());
    tick(&mut s);

    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
    let find = |from: usize, needle: &str| -> usize {
        lines[from..]
            .iter()
            .position(|l| l.contains(needle))
            .map(|p| p + from)
            .unwrap_or_else(|| panic!("no `{needle}` after line {from} in:\n{text}"))
    };
    // The order of the focus line against the first two is not asserted.
    let shown = find(0, "window slot=10 show window=new");
    let opened = find(shown, "window slot=10 editor opened size=300x200");
    let focus = find(0, "window slot=10 gpui-focus in=root");
    let closed_by = find(opened.max(focus), "window slot=10 close cause=button");
    let closed = find(closed_by, "window slot=10 closed editor=done");
    find(closed, "window slot=10 show window=new");

    // A close that stays busy for many ticks says so once, then its end.
    let doc = s.doc();
    s.fake.fail_next("close_editor", busy());
    s.fake.fail_next("close_editor", busy());
    s.cx.update(|_, cx| plugin_windows::close_window(doc, Subject::Plugin(10), cx));
    s.cx.run_until_parked();
    tick(&mut s);
    let text = std::fs::read_to_string(&path).unwrap();
    let count = |needle: &str| text.lines().filter(|l| l.contains(needle)).count();
    assert_eq!(count("slot=10 close retried editor=busy"), 1, "{text}");
    assert_eq!(count("slot=10 close retried editor=done"), 1, "{text}");
}
