//! The icons as drawn (slice 10s): each parses and draws in every theme,
//! takes the text colour around it and no place in the tree, and stands
//! where Swift had it. GPUI's test platform has no GPU, so a drawn icon is
//! what the registry recorded, and its pixels are rasterised here.

mod icon_support;

use std::collections::HashSet;

use gpui::{
    Bounds, Context, DevicePixels, Hsla, IntoElement, ParentElement, Pixels, Render, Styled,
    SvgSize, TestAppContext, Window, blue, div, px, red, rgb, size,
};
use icon_support as scenes;
use serde_json::json;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::editor::{DetailEditorKind, Tool};
use vizdaw_app::theme::themes;
use vizdaw_gpui::icons::{PLACEHOLDER, SIZE, SMALL, icon, svg_for};
use vizdaw_gpui::registry::{DrawnIcon, RegistryScope, SharedRegistry};
use vizdaw_gpui::transport_bar::colors;

/// The icon's tile, as the window's atlas rasterises it on a 1× display.
fn scale(points: f32) -> i32 {
    (points * 2.) as i32
}

#[gpui::test]
fn every_icon_draws_ink_at_every_size_in_every_theme(cx: &mut TestAppContext) {
    scenes::app(cx);
    let renderer = cx.update(|cx| cx.svg_renderer());
    for theme in themes() {
        scenes::use_theme(cx, &theme.id);
        for points in [SMALL, SIZE, PLACEHOLDER] {
            let mut keys = HashSet::new();
            for &icon in AppIcon::ALL {
                let (key, svg) = svg_for(icon, points);
                let at = format!("{key} in {}", theme.id);
                let parsed = renderer
                    .parse_svg(&svg)
                    .unwrap_or_else(|e| panic!("{at}: {e}"));
                let n = scale(points);
                let side = DevicePixels(n);
                let image = renderer
                    .render_parsed(&parsed, SvgSize::ExactSize(size(side, side)))
                    .unwrap_or_else(|e| panic!("{at}: {e}"));
                let alpha: Vec<u8> = image
                    .as_bytes(0)
                    .unwrap()
                    .iter()
                    .skip(3)
                    .step_by(4)
                    .copied()
                    .collect();
                let n = n as usize;
                assert_eq!(alpha.len(), n * n, "{at}");
                let ink = alpha.iter().filter(|a| **a > 0).count();
                assert!(ink > n / 2 && ink < n * n, "{at}: {ink} inked of {}", n * n);
                for corner in [0, n - 1, n * (n - 1), n * n - 1] {
                    assert_eq!(alpha[corner], 0, "{at}: corner {corner}");
                }
                // The window's atlas draws one tile a key: two icons with
                // one role have one file today, and not in every build.
                assert!(keys.insert(key), "{at} is another icon's key too");
            }
        }
    }
}

#[gpui::test]
fn a_theme_change_gives_another_svg(cx: &mut TestAppContext) {
    scenes::app(cx);
    scenes::use_theme(cx, "classic-light");
    let light = svg_for(AppIcon::Loop, SIZE);
    scenes::use_theme(cx, "flat");
    let flat = svg_for(AppIcon::Loop, SIZE);
    assert_ne!(light.0, flat.0, "the atlas would keep the old tile");
    assert_ne!(light.1, flat.1);
    scenes::use_theme(cx, "classic-light");
    assert_eq!(svg_for(AppIcon::Loop, SIZE), light);
}

/// Loop in red text and, unless `alone`, Record in a blue child, between
/// two controls.
struct Icons {
    registry: SharedRegistry,
    alone: bool,
}

impl Render for Icons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut scope = RegistryScope::root(&self.registry);
        div()
            .size_full()
            .text_color(red())
            .child(
                div()
                    .relative()
                    .child(scope.control("button", "Before", true)),
            )
            .child(icon(&scope, AppIcon::Loop, SIZE))
            .children((!self.alone).then(|| {
                div()
                    .text_color(blue())
                    .child(icon(&scope, AppIcon::Record, SMALL))
            }))
            .child(
                div()
                    .relative()
                    .child(scope.control("button", "After", true)),
            )
    }
}

fn icons_view(cx: &mut TestAppContext) -> (SharedRegistry, gpui::WindowHandle<Icons>) {
    let registry = SharedRegistry::default();
    let shared = registry.clone();
    let window = cx.add_window(|_, _| Icons {
        registry: shared,
        alone: false,
    });
    cx.run_until_parked();
    (registry, window)
}

#[gpui::test]
fn an_icon_takes_the_text_colour_around_it(cx: &mut TestAppContext) {
    let (registry, _) = icons_view(cx);
    let drawn: Vec<(AppIcon, Hsla, f32)> = registry
        .borrow()
        .icons()
        .iter()
        .map(|i| (i.icon, i.color, f32::from(i.bounds.size.width)))
        .collect();
    assert_eq!(
        drawn,
        [
            (AppIcon::Loop, red(), SIZE),
            (AppIcon::Record, blue(), SMALL)
        ]
    );
}

#[gpui::test]
fn an_icon_takes_no_index(cx: &mut TestAppContext) {
    let (registry, _) = icons_view(cx);
    let paths: Vec<Vec<u32>> = registry
        .borrow()
        .elements()
        .iter()
        .map(|e| e.path.clone())
        .collect();
    assert_eq!(paths, [vec![0], vec![1]]);
}

#[gpui::test]
fn the_tree_lists_the_icons_of_the_last_frame(cx: &mut TestAppContext) {
    let (registry, window) = icons_view(cx);
    let frame = |y: f32, side: f32| json!({"x": 0.0, "y": y, "width": side, "height": side});
    assert_eq!(
        registry.borrow().tree()["icons"],
        json!([
            {"icon": "mode.loop", "frame": frame(0., SIZE)},
            {"icon": "transport.record", "frame": frame(SIZE, SMALL)},
        ])
    );
    window
        .update(cx, |v, _, cx| {
            v.alone = true;
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        registry.borrow().tree()["icons"],
        json!([{"icon": "mode.loop", "frame": frame(0., SIZE)}])
    );
}

/// The icons left of `text` on its line.
fn leading(icons: &[DrawnIcon], text: Bounds<Pixels>) -> Vec<DrawnIcon> {
    icons
        .iter()
        .filter(|i| {
            let y = i.bounds.center().y;
            i.bounds.right() <= text.left() && y > text.top() && y < text.bottom()
        })
        .cloned()
        .collect()
}

#[gpui::test]
fn the_banners_lead_with_their_icon(cx: &mut TestAppContext) {
    let mut s = scenes::banners(cx);
    let icons = s.icons();
    for (start, icon) in [
        ("The audio device runs at 44.1 kHz", AppIcon::Muted),
        (
            "2 media files are not in the project format",
            AppIcon::Warning,
        ),
        ("Disk too slow", AppIcon::DiskSlow),
        (scenes::PROBLEM, AppIcon::Problem),
    ] {
        let text = s
            .elements()
            .into_iter()
            .find(|e| e.role == "text" && e.label.starts_with(start))
            .unwrap_or_else(|| panic!("no banner {start:?}"));
        let led = leading(&icons, text.bounds);
        assert_eq!(led.len(), 1, "{start:?}: {led:?}");
        assert_eq!(led[0].icon, icon, "{start:?}");
        assert_eq!(led[0].bounds.size, size(px(SIZE), px(SIZE)));
        assert_eq!(led[0].color, Hsla::from(rgb(colors::dim())));
    }
}

/// A tool's button, in points.
const TOOL_SEGMENT: f32 = 34.;

/// The buttons `label` of the `role`, the highest on the screen first.
fn top_down(s: &mut scenes::Setup, label: &str) -> Vec<vizdaw_gpui::registry::Element> {
    let mut all = s.all("button", label);
    all.sort_by(|a, b| a.bounds.origin.y.partial_cmp(&b.bounds.origin.y).unwrap());
    all
}

/// The icons `button` holds, as a list of their cases.
fn holds(icons: &[DrawnIcon], button: &vizdaw_gpui::registry::Element) -> Vec<AppIcon> {
    scenes::icons_in(icons, button.bounds)
        .into_iter()
        .map(|i| i.icon)
        .collect()
}

#[gpui::test]
fn the_tools_are_icons(cx: &mut TestAppContext) {
    let mut s = scenes::editor(cx, DetailEditorKind::PianoRoll);
    let icons = s.icons();
    for (label, icon) in [
        ("Arrow", AppIcon::Arrow),
        ("Pencil", AppIcon::Pencil),
        ("Eraser", AppIcon::Eraser),
    ] {
        let buttons = top_down(&mut s, label);
        assert_eq!(
            buttons.len(),
            2,
            "{label}: the arrangement's and the roll's"
        );
        for button in &buttons {
            assert_eq!(holds(&icons, button), vec![icon], "{label}");
            assert_eq!(button.bounds.size.width, px(TOOL_SEGMENT), "{label}");
            assert_eq!(button.selected, label == "Arrow", "{label}");
        }
    }
    // A click on the roll's "Pencil" is the arrangement's tool too.
    let roll = top_down(&mut s, "Pencil")[1].bounds.center();
    s.click_at(roll);
    assert_eq!(s.model(|d| d.tool()), Tool::Pencil);
    for button in top_down(&mut s, "Pencil") {
        assert!(button.selected);
    }
    for button in top_down(&mut s, "Arrow") {
        assert!(!button.selected);
    }
    // The arrangement alone has them too.
    let mut s = scenes::arrangement(cx);
    let icons = s.icons();
    let pencil = s.element("button", "Pencil");
    assert_eq!(holds(&icons, &pencil), vec![AppIcon::Pencil]);
    s.click("button", "Eraser");
    assert_eq!(s.model(|d| d.tool()), Tool::Eraser);
    assert!(s.element("button", "Eraser").selected);
}

#[gpui::test]
fn the_drum_tools_are_icons(cx: &mut TestAppContext) {
    let mut s = scenes::editor(cx, DetailEditorKind::DrumGrid);
    let icons = s.icons();
    for (label, icon) in [("Paint", AppIcon::Pencil), ("Erase", AppIcon::Eraser)] {
        let button = s.element("button", label);
        assert_eq!(holds(&icons, &button), vec![icon], "{label}");
        assert_eq!(button.bounds.size.width, px(TOOL_SEGMENT), "{label}");
    }
}
