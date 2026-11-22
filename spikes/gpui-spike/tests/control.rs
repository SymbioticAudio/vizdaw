#![allow(clippy::result_large_err)]
use gpui::TestAppContext;
use gpui_spike::shell::SpikeWindow;

fn id_of(tree: &serde_json::Value, label: &str) -> String {
    tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["label"] == label)
        .unwrap_or_else(|| panic!("no {label} in {tree}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[gpui::test]
fn drawn_buttons_appear_in_the_tree_and_click_by_id(cx: &mut TestAppContext) {
    let w = cx.add_window(SpikeWindow::new);
    cx.run_until_parked();
    let tree = w.read_with(cx, |v, _| v.registry.borrow().tree()).unwrap();
    let id = id_of(&tree, "Bump");
    w.update(cx, |v, window, cx| v.press(&id, window, cx))
        .unwrap()
        .unwrap();
    assert_eq!(w.read_with(cx, |v, _| v.counter.0).unwrap(), 1);
}

#[gpui::test]
fn clicking_an_unknown_id_is_no_element(cx: &mut TestAppContext) {
    let w = cx.add_window(SpikeWindow::new);
    cx.run_until_parked();
    let err = w
        .update(cx, |v, window, cx| v.press("0.9:00000000", window, cx))
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code.as_str(), "no_element");
}

#[gpui::test]
fn channel_commands_reach_the_window(cx: &mut TestAppContext) {
    use core_control::request::{Button, Command, Pointer, StateTarget};
    let w = cx.add_window(SpikeWindow::new);
    cx.run_until_parked();
    let tree = w
        .update(cx, |v, window, cx| {
            gpui_spike::control::handle(
                &Command::UiTree {
                    window: None,
                    max_depth: 64,
                },
                v,
                window,
                cx,
            )
        })
        .unwrap()
        .unwrap();
    let id = id_of(&tree, "Bump");
    let click = Command::UiClick {
        window: None,
        at: Pointer::Element(core_control::element::parse(&id).unwrap()),
        button: Button::Left,
        count: 1,
        modifiers: Default::default(),
    };
    w.update(cx, |v, window, cx| {
        gpui_spike::control::handle(&click, v, window, cx)
    })
    .unwrap()
    .unwrap();
    let state = w
        .update(cx, |v, window, cx| {
            gpui_spike::control::handle(
                &Command::StateGet {
                    target: StateTarget::Windows,
                    window: None,
                },
                v,
                window,
                cx,
            )
        })
        .unwrap()
        .unwrap();
    assert_eq!(state["spike"]["counter"], 1);
}
