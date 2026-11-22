use gpui::{Focusable, TestAppContext};
use gpui_spike::shell::{Bump, SpikeWindow};

#[gpui::test]
fn bump_action_increments_counter_when_pane_focused(cx: &mut TestAppContext) {
    let w = cx.add_window(SpikeWindow::new);
    w.update(cx, |v, window, cx| {
        window.focus(&v.focus_handle(cx));
        window.dispatch_action(Box::new(Bump), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(w.read_with(cx, |v, _| v.counter.0).unwrap(), 1);
}

#[gpui::test]
fn letter_shortcut_types_into_text_field_instead_of_bumping(cx: &mut TestAppContext) {
    cx.update(gpui_spike::shell::install);
    let w = cx.add_window(SpikeWindow::new);
    w.update(cx, |v, window, cx| {
        window.focus(&v.text.focus_handle(cx));
    })
    .unwrap();
    cx.simulate_keystrokes(*w, "b");
    cx.run_until_parked();
    assert_eq!(w.read_with(cx, |v, _| v.counter.0).unwrap(), 0);
    let text = w
        .read_with(cx, |v, cx| v.text.read(cx).text().to_owned())
        .unwrap();
    assert_eq!(text, "b");
}

#[gpui::test]
fn letter_shortcut_bumps_when_pane_focused(cx: &mut TestAppContext) {
    cx.update(gpui_spike::shell::install);
    let w = cx.add_window(SpikeWindow::new);
    w.update(cx, |v, window, cx| window.focus(&v.focus_handle(cx)))
        .unwrap();
    cx.simulate_keystrokes(*w, "b");
    cx.run_until_parked();
    assert_eq!(w.read_with(cx, |v, _| v.counter.0).unwrap(), 1);
}
