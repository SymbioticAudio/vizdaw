#![allow(clippy::result_large_err)]
use gpui::{Bounds, point, px, size};
use gpui_spike::registry::Registry;

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

#[test]
fn element_id_matches_control_channel_rule() {
    let mut r = Registry::default();
    r.record(&[0, 2], "button", "Bump", bounds(10., 10., 60., 24.), true);
    let t = r.tree();
    let id = t["nodes"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        id,
        format!("0.2:{:08x}", core_control::element::check("button", "Bump"))
    );
    assert_eq!(t["nodes"][0]["frame"]["width"], 60.0);
    assert_eq!(t["nodes"][0]["actions"][0], "press");
}

#[test]
fn stale_id_after_relabel_is_no_element() {
    let mut r = Registry::default();
    r.record(&[0], "button", "Bump", bounds(0., 0., 1., 1.), true);
    let id = r.tree()["nodes"][0]["id"].as_str().unwrap().to_owned();
    r.clear();
    r.record(&[0], "button", "Reset", bounds(0., 0., 1., 1.), true);
    assert_eq!(r.resolve(&id).unwrap_err().code.as_str(), "no_element");
}

#[test]
fn resolve_finds_the_recorded_element() {
    let mut r = Registry::default();
    r.record(&[0], "button", "A", bounds(0., 0., 1., 1.), true);
    r.record(&[1], "button", "B", bounds(5., 5., 10., 10.), true);
    let id = r.tree()["nodes"][1]["id"].as_str().unwrap().to_owned();
    assert_eq!(r.resolve(&id).unwrap().label, "B");
}
