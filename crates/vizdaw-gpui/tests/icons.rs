//! The icons as drawn (slice 10s): each parses and draws in every theme,
//! takes the text colour around it and no place in the tree, and stands
//! where Swift had it. GPUI's test platform has no GPU, so a drawn icon is
//! what the registry recorded, and its pixels are rasterised here.

mod icon_support;

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{
    Bounds, Context, DevicePixels, Hsla, IntoElement, ParentElement, Pixels, Render, Styled,
    SvgSize, TestAppContext, VisualTestContext, Window, blue, div, point, px, red, rgb, size,
};
use icon_support as scenes;
use serde_json::json;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::editor::{DetailEditorKind, PaneSide, PaneView, Tool};
use vizdaw_app::mixer::VcaStripLabels;
use vizdaw_app::select_modify::model::DroppedAxis;
use vizdaw_app::select_modify::{AmountKind, CurveKind, ModifyKind, PanelTask, WaveKind};
use vizdaw_app::strip_chart::{LineCurve, ShapeKind};
use vizdaw_app::testing::{
    FakeCore, FakeSession, JobScript, demo_fake, ext_dest, lane_row, media_fake, mixer_fake,
    strip_row, synth_fake,
};
use vizdaw_app::theme::themes;
use vizdaw_app::transport_bar::{TransportItem, TransportLayout};
use vizdaw_ffi::edit::LaneInputRow;
use vizdaw_ffi::input_fx::{InputFxKindRow, InputFxRow};
use vizdaw_ffi::mixer::{MidiMixRow, MixerSnapshot, StripKindRow};
use vizdaw_ffi::{
    BounceCheckRow, DawprojectInfoRow, ForDawCheckRow, MergePreviewRow, ReportItemRow,
    ReportKindRow, ReportRow, StemTrackRow, StemsInfoRow, VizError,
};
use vizdaw_gpui::FileCommand;
use vizdaw_gpui::appearance::current;
use vizdaw_gpui::arrangement::bar_icon_title;
use vizdaw_gpui::icons::{PLACEHOLDER, SIZE, SMALL, icon, svg_for};
use vizdaw_gpui::registry::{DrawnIcon, RegistryScope, SharedRegistry};
use vizdaw_gpui::settings_window::SettingsTab;
use vizdaw_gpui::transport_bar::{
    LabelWidths, MORE, PADDING, PLAY_HELP, Piece, Plan, STOP_HELP, Shows, colors, hold_help,
    pane_help,
};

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

/// With an icon that is MIT in every build: a failure prints its bytes.
#[gpui::test]
fn a_theme_change_gives_another_svg(cx: &mut TestAppContext) {
    scenes::app(cx);
    scenes::use_theme(cx, "classic-light");
    let light = svg_for(AppIcon::Record, SIZE);
    scenes::use_theme(cx, "flat");
    let flat = svg_for(AppIcon::Record, SIZE);
    assert_ne!(light.0, flat.0, "the atlas would keep the old tile");
    assert_ne!(light.1, flat.1);
    scenes::use_theme(cx, "classic-light");
    assert_eq!(svg_for(AppIcon::Record, SIZE), light);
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
    // The Split tool is the arrangement's alone (slice midi-regions Task
    // 11): the roll's bar keeps three tools.
    let split = top_down(&mut s, "Split");
    assert_eq!(split.len(), 1, "the arrangement's only");
    assert_eq!(holds(&icons, &split[0]), vec![AppIcon::SplitTool]);
    assert_eq!(split[0].bounds.size.width, px(TOOL_SEGMENT));
    s.click_at(split[0].bounds.center());
    assert_eq!(s.model(|d| d.tool()), Tool::Split);
    assert!(top_down(&mut s, "Split")[0].selected);
    // The roll treats it as the Arrow: its Arrow shows chosen.
    let arrows = top_down(&mut s, "Arrow");
    assert!(!arrows[0].selected, "the arrangement's Arrow");
    assert!(arrows[1].selected, "the roll's Arrow");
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

#[gpui::test]
fn the_strip_chart_modes_are_icons(cx: &mut TestAppContext) {
    use vizdaw_app::strip_chart::StripMode;
    let mut s = scenes::editor(cx, DetailEditorKind::StripChart);
    // The arrangement's own tool buttons, to compare with.
    let tool_width = s.element("button", "Pencil").bounds.size.width;
    for theme in themes() {
        scenes::use_theme(cx, &theme.id);
        s.cx.update(|w, _| w.refresh());
        s.cx.run_until_parked();
        let icons = s.icons();
        for (label, icon) in [
            ("Draw", AppIcon::Pencil),
            ("Modify", AppIcon::Modify),
            ("Erase", AppIcon::Eraser),
        ] {
            let button = s.element("button", label);
            assert_eq!(
                holds(&icons, &button),
                vec![icon],
                "{label} in {}",
                theme.id
            );
            assert_eq!(button.bounds.size.width, tool_width, "{label}");
            assert_eq!(button.bounds.size.width, px(TOOL_SEGMENT), "{label}");
        }
        assert!(s.element("button", "Draw").selected, "{}", theme.id);
    }
    // A click on each switches the mode.
    for (label, mode) in [
        ("Modify", StripMode::Modify),
        ("Erase", StripMode::Erase),
        ("Draw", StripMode::Draw),
    ] {
        s.click("button", label);
        assert_eq!(s.model(|d| d.strip_settings().mode), mode, "{label}");
        assert!(s.element("button", label).selected, "{label}");
    }
}

/// The colour `button`'s `icon` is drawn in.
fn colour_of(s: &mut scenes::Setup, button: &str, icon: AppIcon) -> Hsla {
    let bounds = s.element("button", button).bounds;
    let held = scenes::icons_in(&s.icons(), bounds);
    assert_eq!(held.len(), 1, "{button}: {held:?}");
    assert_eq!(held[0].icon, icon, "{button}");
    assert_eq!(held[0].bounds.size, size(px(SIZE), px(SIZE)), "{button}");
    held[0].color
}

/// The demo with Groove armed, so Record starts.
fn armed_fake() -> FakeSession {
    let f = demo_fake();
    let mut groove = lane_row(30, "Groove", false);
    groove.arm = true;
    groove.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    f.set_lanes(3, vec![groove]);
    f
}

#[gpui::test]
fn the_transport_bar_draws_its_icons(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, armed_fake());
    s.set_bar("cluster,loop,record_options,click,panes,faults");
    // Each in its button's text colour.
    let text = Hsla::from(rgb(colors::text()));
    let record = Hsla::from(rgb(current().state.record.rgb));
    for (button, icon, colour) in [
        ("Return to Start", AppIcon::ReturnToStart, text),
        ("Rewind", AppIcon::Rewind, text),
        ("Fast Forward", AppIcon::FastForward, text),
        ("Play", AppIcon::Play, text),
        ("Record", AppIcon::Record, record),
        ("Record Options", AppIcon::MenuDown, text),
        ("Loop", AppIcon::Loop, text),
        // The scripted session has no click settings yet.
        (
            "Click Options",
            AppIcon::MenuDown,
            rgb(colors::disabled()).into(),
        ),
    ] {
        assert_eq!(colour_of(&mut s, button, icon), colour, "{button}");
    }
    // A shown pane's toggle is chosen: its icon in the ink on the accent.
    let ink = Hsla::from(rgb(current().accent.on_accent.rgb));
    for (button, icon) in [
        ("Left Pane", AppIcon::LeftPane),
        ("Bottom Pane", AppIcon::BottomPane),
        ("Right Pane", AppIcon::RightPane),
    ] {
        let shown = s.element("button", button).value.as_deref() == Some("on");
        let colour = if shown { ink } else { text };
        assert_eq!(colour_of(&mut s, button, icon), colour, "{button}");
    }
    let click = s.element("button", "Click");
    assert_eq!(holds(&s.icons(), &click), vec![], "Click is its word");

    s.click("button", "Play");
    assert_eq!(
        colour_of(&mut s, "Stop", AppIcon::Stop),
        rgb(colors::playing()).into()
    );
    s.click("button", "Stop");
    colour_of(&mut s, "Play", AppIcon::Play);

    s.click("button", "Record");
    assert_eq!(
        colour_of(&mut s, "Stop Recording", AppIcon::Recording),
        record
    );
    s.click("button", "Stop Recording");
    colour_of(&mut s, "Record", AppIcon::Record);

    assert!(s.find("button", "Faults").is_none());
    s.fake
        .set_transport(|t| t.faults = vec!["stream-underrun".into()]);
    s.update_model(|d| {
        let _ = d.poll_transport();
    });
    assert_eq!(
        colour_of(&mut s, "Faults", AppIcon::FaultIndicator),
        rgb(colors::error()).into()
    );
}

#[gpui::test]
fn a_disabled_transport_button_draws_a_disabled_icon(cx: &mut TestAppContext) {
    let mut s = scenes::no_sequence(cx);
    let disabled = Hsla::from(rgb(colors::disabled()));
    let text = Hsla::from(rgb(colors::text()));
    assert_ne!(disabled, text);
    let buttons = [
        ("Return to Start", AppIcon::ReturnToStart),
        ("Rewind", AppIcon::Rewind),
        ("Fast Forward", AppIcon::FastForward),
        ("Play", AppIcon::Play),
        ("Record", AppIcon::Record),
    ];
    for (button, icon) in buttons {
        assert!(!s.element("button", button).enabled, "{button}");
        assert_eq!(colour_of(&mut s, button, icon), disabled, "{button}");
    }
    let mut s = scenes::document(cx, demo_fake());
    for (button, icon) in &buttons[..4] {
        assert!(s.element("button", button).enabled, "{button}");
        assert_eq!(colour_of(&mut s, button, *icon), text, "{button}");
    }
}

/// A command button's icon and the gap after it.
const COMMAND_ICON: f32 = SIZE + 4.;

#[gpui::test]
fn a_command_button_fits_its_icon(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, demo_fake());
    // Save under the Mixer button's word, so the two differ by the icon.
    s.set_bar("cluster,command:window.mixer,command:file.save:Mixer");
    let icons = s.icons();
    let mixer = s.element("button", "Mixer").bounds;
    let save = s.element("button", "Save").bounds;
    assert_eq!(scenes::icons_in(&icons, save), vec![], "Save has no icon");
    let held = scenes::icons_in(&icons, mixer);
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].icon, AppIcon::Mixer);
    // To the point: a layout may round each button's edges.
    let wider = f32::from(mixer.size.width - save.size.width);
    assert!((wider - COMMAND_ICON).abs() <= 1., "{wider} wider");
    let icon = held[0].bounds;
    assert_eq!(icon.size, size(px(SIZE), px(SIZE)));
    assert_eq!(icon.left() - mixer.left(), px(12.), "the padding");
    assert!(icon.top() >= mixer.top() && icon.bottom() <= mixer.bottom());

    // The bar counts the icon: the button shows where it fits and folds a
    // point before it would be cut (its text's width is rounded up).
    s.set_bar("cluster,command:window.mixer");
    let needs = f32::from(s.element("button", "Mixer").bounds.right()) + PADDING;
    for (width, shown) in [(needs.ceil() + 1., true), (needs.floor() - 1., false)] {
        s.cx.simulate_resize(size(px(width), px(scenes::HEIGHT)));
        s.cx.run_until_parked();
        assert_eq!(s.find("button", "Mixer").is_some(), shown, "at {width}");
        assert_eq!(s.find("button", MORE).is_some(), !shown, "at {width}");
    }
}

#[gpui::test]
fn a_folded_loop_stays_text(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, demo_fake());
    s.set_bar("cluster,bar,time,tempo,signature,loop");
    s.cx.simulate_resize(size(px(440.), px(scenes::HEIGHT)));
    s.cx.run_until_parked();
    s.click("button", MORE);
    assert!(s.find("menuitem", "Loop").is_some());
    let icons = s.icons();
    assert!(icons.iter().all(|i| i.icon != AppIcon::Loop), "{icons:?}");
}

/// The items the standard bar folds into » at `width`, its texts measured
/// in the window's font as the bar itself measures them.
fn folded_at(s: &mut scenes::Setup, width: f32) -> Vec<TransportItem> {
    s.cx.simulate_resize(size(px(width), px(720.)));
    s.cx.run_until_parked();
    let layout = TransportLayout::standard();
    let shows = s.cx.update(|window, _| Shows::measured(None, window));
    Plan::new(&layout, width, shows).folded_items()
}

/// The bar of a window 1152 points wide (the e2e's and the Linux CI's)
/// folds what it folded before Record mode and the loop fields changed
/// their width; at the names scenes' 2400 nothing folds.
#[gpui::test]
fn the_bar_folds_as_before_at_1152(cx: &mut TestAppContext) {
    use TransportItem::*;
    let mut s = scenes::document(cx, demo_fake());
    assert_eq!(
        folded_at(&mut s, 1152.),
        vec![EditFields, LoopFields, MainView, Panes]
    );
    assert_eq!(folded_at(&mut s, 2400.), vec![]);
}

/// A Record mode button's width, and Follow's.
const CLUSTER_BUTTON: f32 = 32.;

#[gpui::test]
fn the_record_mode_and_follow_are_icons(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, armed_fake());
    s.set_bar("cluster,replace_overdub");
    let mode = s.element("button", "Record mode: Overdub");
    assert_eq!(holds(&s.icons(), &mode), vec![AppIcon::RecordOverdub]);
    assert_eq!(mode.bounds.size.width, px(CLUSTER_BUTTON));
    assert_eq!(mode.value.as_deref(), Some("on"));
    assert!(!mode.selected);
    // While recording and in overdub, the chosen button's ink, dimmed.
    s.click("button", "Record");
    let (_, ink) = colors::chosen_disabled();
    assert_eq!(
        colour_of(&mut s, "Record mode: Overdub", AppIcon::RecordOverdub),
        ink
    );
    s.click("button", "Stop Recording");

    s.click("button", "Record mode: Overdub");
    let mode = s.element("button", "Record mode: Replace");
    assert_eq!(holds(&s.icons(), &mode), vec![AppIcon::RecordReplace]);
    assert_eq!(mode.bounds.size.width, px(CLUSTER_BUTTON));
    assert_eq!(mode.value.as_deref(), Some("off"));
    assert!(!mode.selected);
    let text = Hsla::from(rgb(colors::text()));
    assert_eq!(
        colour_of(&mut s, "Record mode: Replace", AppIcon::RecordReplace),
        text
    );
    s.click("button", "Record");
    assert!(!s.element("button", "Record mode: Replace").enabled);
    assert_eq!(
        colour_of(&mut s, "Record mode: Replace", AppIcon::RecordReplace),
        Hsla::from(rgb(colors::disabled()))
    );
    s.click("button", "Stop Recording");

    let mut s = scenes::arrangement(cx);
    let follow = s.element("button", "Follow");
    assert_eq!(holds(&s.icons(), &follow), vec![AppIcon::Follow]);
    assert_eq!(follow.bounds.size.width, px(TOOL_SEGMENT));
    assert_eq!(follow.value.as_deref(), Some("on"));
    assert!(!follow.selected);
    s.click("button", "Follow");
    let follow = s.element("button", "Follow");
    assert_eq!(follow.value.as_deref(), Some("off"));
    assert!(!follow.selected);
    assert_eq!(holds(&s.icons(), &follow), vec![AppIcon::Follow]);
}

/// What the icon-only bar buttons say under the pointer.
#[test]
fn an_icon_only_bar_button_is_titled_by_its_help_else_its_name() {
    assert_eq!(bar_icon_title("Follow", None), "Follow");
    assert_eq!(
        bar_icon_title("Follow", Some("Scroll with it")),
        "Scroll with it"
    );
}

/// The line the fields of `button` ("Loop Start") are on, and their icon.
fn loop_range_icon(s: &mut scenes::Setup) -> DrawnIcon {
    let icons: Vec<DrawnIcon> = s
        .icons()
        .into_iter()
        .filter(|i| i.icon == AppIcon::LoopRange)
        .collect();
    assert_eq!(icons.len(), 1, "{icons:?}");
    icons[0].clone()
}

fn led_the_fields(s: &mut scenes::Setup) {
    let icon = loop_range_icon(s);
    let start = s.element("textfield", "Loop Start").bounds;
    let end = s.element("textfield", "Loop End").bounds;
    assert_eq!(icon.bounds.size, size(px(SIZE), px(SIZE)));
    // Left of the "Loop Start" label, which is left of its field.
    assert!(icon.bounds.right() < start.left() - px(24.), "{icon:?}");
    assert!(start.right() < end.left());
    let line = start.center().y;
    assert!((icon.bounds.center().y - line).abs() <= px(1.), "{icon:?}");
}

#[gpui::test]
fn the_loop_fields_lead_with_their_icon(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, demo_fake());
    s.set_bar("cluster,loop_fields");
    led_the_fields(&mut s);
    // What the bar plans is what it draws, from the icon to the last field.
    let labels = s.cx.update(|window, _| LabelWidths::measure(window));
    let icon = loop_range_icon(&mut s).bounds;
    let end = s.element("textfield", "Loop End").bounds;
    let drawn = f32::from(end.right() - icon.left());
    let planned = Piece::LoopFields.width(&labels);
    assert!(
        (drawn - planned).abs() <= 1.,
        "{drawn} drawn, {planned} planned"
    );
    // The Position and Edit fields have none.
    s.set_bar("cluster,position_field,edit_fields");
    assert!(s.icons().iter().all(|i| i.icon != AppIcon::LoopRange));

    // Folded, the » popover has it too.
    s.set_bar("cluster,loop_fields");
    s.cx.simulate_resize(size(px(400.), px(scenes::HEIGHT)));
    s.cx.run_until_parked();
    assert!(s.find("textfield", "Loop Start").is_none());
    s.click("button", MORE);
    s.click("menuitem", "Loop Start and End");
    led_the_fields(&mut s);
}

/// What the buttons say under the pointer (GPUI's test platform doesn't
/// expose a shown tooltip).
#[test]
fn the_transport_hover_titles_are_swifts() {
    assert_eq!(
        hold_help(false, true),
        "Rewind one bar; hold to wind; \u{21e7}-click: previous marker"
    );
    assert_eq!(
        hold_help(true, true),
        "Fast Forward one bar; hold to wind; \u{21e7}-click: next marker"
    );
    assert_eq!(
        hold_help(false, false),
        "Rewind one bar; hold to wind; Shift-click: previous marker"
    );
    assert_eq!(
        hold_help(true, false),
        "Fast Forward one bar; hold to wind; Shift-click: next marker"
    );
    assert_eq!((PLAY_HELP, STOP_HELP), ("Play (Space)", "Stop (Space)"));
    let key = Some("\u{2303}\u{2318}\u{2190}");
    assert_eq!(
        pane_help(PaneSide::Left, key),
        "Left Pane (\u{2303}\u{2318}\u{2190})"
    );
    assert_eq!(pane_help(PaneSide::Right, None), "Right Pane");
}

/// Every button `label` in the scene holds exactly `icon`, and there are
/// `count` of them.
fn all_draw(s: &mut scenes::Setup, label: &str, icon: AppIcon, count: usize) {
    let buttons = top_down(s, label);
    assert_eq!(buttons.len(), count, "{label}: {buttons:?}");
    let icons = s.icons();
    for b in &buttons {
        assert_eq!(holds(&icons, b), vec![icon], "{label}");
    }
}

#[gpui::test]
fn the_editor_bars_draw_their_icons(cx: &mut TestAppContext) {
    use vizdaw_app::sequences::NEW_SEQUENCE;
    use vizdaw_gpui::audio_editor::{
        SHORTER_WAVEFORM, TALLER_WAVEFORM, ZOOM_IN as AUDIO_ZOOM_IN, ZOOM_OUT as AUDIO_ZOOM_OUT,
    };
    use vizdaw_gpui::detail_pane::CLOSE;
    use vizdaw_gpui::drum_grid::ADD_ROW;
    use vizdaw_gpui::piano_roll::{SHORTER_ROWS, TALLER_ROWS, ZOOM_IN, ZOOM_OUT};

    // The arrangement's own, alone.
    let mut s = scenes::arrangement(cx);
    all_draw(
        &mut s,
        vizdaw_gpui::arrangement::ZOOM_OUT,
        AppIcon::ZoomOut,
        1,
    );
    all_draw(
        &mut s,
        vizdaw_gpui::arrangement::ZOOM_IN,
        AppIcon::ZoomIn,
        1,
    );

    // The Piano Roll's bar, under the arrangement's.
    let mut s = scenes::editor(cx, DetailEditorKind::PianoRoll);
    all_draw(&mut s, ZOOM_OUT, AppIcon::ZoomOut, 2);
    all_draw(&mut s, ZOOM_IN, AppIcon::ZoomIn, 2);
    all_draw(&mut s, SHORTER_ROWS, AppIcon::Collapse, 1);
    all_draw(&mut s, TALLER_ROWS, AppIcon::Expand, 1);
    all_draw(&mut s, CLOSE, AppIcon::Close, 1);

    let mut s = scenes::audio_editor(cx, true);
    all_draw(&mut s, AUDIO_ZOOM_OUT, AppIcon::ZoomOut, 2);
    all_draw(&mut s, AUDIO_ZOOM_IN, AppIcon::ZoomIn, 2);
    all_draw(&mut s, SHORTER_WAVEFORM, AppIcon::Collapse, 1);
    all_draw(&mut s, TALLER_WAVEFORM, AppIcon::Expand, 1);

    let mut s = scenes::editor(cx, DetailEditorKind::DrumGrid);
    all_draw(&mut s, ADD_ROW, AppIcon::Add, 1);

    let mut s = scenes::sequences(cx);
    all_draw(&mut s, NEW_SEQUENCE, AppIcon::SequenceNew, 1);
}

/// One editor bar button: its scene's label, what it draws and its width.
struct BarCase {
    label: &'static str,
    icon: AppIcon,
    width: Option<f32>,
    value: Option<&'static str>,
}

fn bar_case_holds(s: &mut scenes::Setup, c: &BarCase) {
    let b = s.element("button", c.label);
    assert_eq!(holds(&s.icons(), &b), vec![c.icon], "{}", c.label);
    if let Some(w) = c.width {
        assert_eq!(b.bounds.size.width, px(w), "{}", c.label);
    }
    assert_eq!(b.value.as_deref(), c.value, "{}", c.label);
    assert!(!b.selected, "{}", c.label);
}

/// The icon of a button drawn beside its text: inside the button, at its
/// left, with the text's room after it.
fn leads(s: &mut scenes::Setup, label: &str, icon: AppIcon) {
    let b = s.element("button", label);
    let pic = scenes::icons_in(&s.icons(), b.bounds)
        .into_iter()
        .find(|i| i.icon == icon)
        .unwrap_or_else(|| panic!("{label}: no {icon:?}"));
    assert_eq!(pic.bounds.size, size(px(SIZE), px(SIZE)), "{label}");
    assert!(pic.bounds.left() - b.bounds.left() < px(12.), "{label}");
    assert!(b.bounds.right() - pic.bounds.right() > px(30.), "{label}");
}

#[gpui::test]
fn the_editor_bars_draw_their_new_icons(cx: &mut TestAppContext) {
    let mut s = scenes::editor(cx, DetailEditorKind::PianoRoll);
    for c in [
        BarCase {
            label: "Keyboard",
            icon: AppIcon::LaneKeyboard,
            width: Some(TOOL_SEGMENT),
            value: Some("on"),
        },
        BarCase {
            label: "Exact",
            icon: AppIcon::Exact,
            width: Some(TOOL_SEGMENT),
            value: Some("off"),
        },
        BarCase {
            label: "Expression",
            icon: AppIcon::LaneExpression,
            width: Some(TOOL_SEGMENT),
            value: Some("on"),
        },
        BarCase {
            label: "Open in Window",
            icon: AppIcon::OpenWindow,
            width: Some(TOOL_SEGMENT),
            value: None,
        },
    ] {
        bar_case_holds(&mut s, &c);
    }
    let tracks = s.element("button", "Tracks");
    assert_eq!(tracks.bounds.size.width, px(80.));
    assert_eq!(tracks.value, None);
    assert!(!tracks.selected);
    leads(&mut s, "Tracks", AppIcon::LaneTracks);

    // A click still does what it did, and the value follows.
    s.click("button", "Exact");
    assert!(s.model(|d| d.exact_mode()));
    let exact = s.element("button", "Exact");
    assert_eq!(exact.value.as_deref(), Some("on"));
    assert!(!exact.selected);
    s.click("button", "Keyboard");
    assert!(!s.model(|d| d.layout().piano_roll.show_keyboard));
    assert_eq!(
        s.element("button", "Keyboard").value.as_deref(),
        Some("off")
    );

    let mut s = scenes::audio_editor(cx, true);
    bar_case_holds(
        &mut s,
        &BarCase {
            label: "Fit Region",
            icon: AppIcon::Fit,
            width: None,
            value: Some("Fit the region to the pane"),
        },
    );

    let mut s = scenes::editor(cx, DetailEditorKind::List);
    let insert = s.element("button", "Insert Note");
    assert_eq!(insert.bounds.size.width, px(166.));
    assert_eq!(insert.value, None);
    leads(&mut s, "Insert Note", AppIcon::ListInsert);
    let columns = s.element("button", "Columns");
    assert_eq!(columns.bounds.size.width, px(100.));
    assert!(!columns.selected);
    leads(&mut s, "Columns", AppIcon::ListColumns);
}

#[gpui::test]
fn the_select_and_modify_headings_lead_with_icons(cx: &mut TestAppContext) {
    let (s, panel) = scenes::modify_panel(cx);
    let (elements, icons) = panel_menu(&s, &panel);
    for (title, pic) in [("Select", AppIcon::Select), ("Modify", AppIcon::Modify)] {
        let b = elements
            .iter()
            .find(|e| e.role == "checkbox" && e.label == title)
            .unwrap_or_else(|| panic!("{title}"));
        let held: Vec<DrawnIcon> = scenes::icons_in(&icons, b.bounds);
        assert_eq!(
            held.iter().map(|i| i.icon).collect::<Vec<_>>(),
            vec![pic],
            "{title}"
        );
        let at = held[0].bounds;
        assert_eq!(at.size, size(px(SIZE), px(SIZE)), "{title}");
        // After the box, before the title.
        assert!(at.left() - b.bounds.left() > px(10.), "{title}");
        assert!(b.bounds.right() - at.right() > px(30.), "{title}");
    }
    let select = elements
        .iter()
        .find(|e| e.role == "checkbox" && e.label == "Select")
        .unwrap();
    assert!(select.selected, "Select is on");
}

#[gpui::test]
fn the_expression_menu_marks_pitch_bend(cx: &mut TestAppContext) {
    let mut s = scenes::editor(cx, DetailEditorKind::PianoRoll);
    s.cx.simulate_resize(gpui::size(px(1152.), px(720.)));
    s.cx.run_until_parked();
    let side = s.element("button", "Bend");
    assert!(
        scenes::icons_in(&s.icons(), side.bounds).is_empty(),
        "the side column stays text"
    );
    s.click("button", "Bend");
    let rows = menu_icons(&mut s);
    assert_eq!(rows.len(), 11, "{rows:?}");
    assert_eq!(rows[0].0, "Per-Note Pitch Bend");
    assert_eq!(rows[0].1, Some(AppIcon::LaneBend));
    assert!(rows[1..].iter().all(|r| r.1.is_none()), "{rows:?}");
}

#[test]
fn the_icon_toggles_say_their_name_on_hover() {
    use vizdaw_app::piano_roll::EXPRESSION;
    use vizdaw_gpui::detail_pane::open_in_window_help;
    use vizdaw_gpui::piano_roll::{EXACT_HELP, KEYBOARD};
    assert_eq!(bar_icon_title(KEYBOARD, None), "Keyboard");
    assert_eq!(bar_icon_title(EXPRESSION, None), "Expression");
    assert_eq!(
        bar_icon_title("Exact", Some(EXACT_HELP)),
        "Exact mode: a drag opens Select and Modify with its amounts (\u{2303}\u{2318}E)"
    );
    assert_eq!(open_in_window_help(None), "Open in Window");
    assert_eq!(
        open_in_window_help(Some("\u{2303}\u{2318}L")),
        "Open in Window (\u{2303}\u{2318}L)"
    );
}

/// The icons of `icon` that are `side` points square, in paint order.
fn sized(icons: &[DrawnIcon], icon: AppIcon, side: f32) -> Vec<DrawnIcon> {
    icons
        .iter()
        .filter(|i| i.icon == icon && i.bounds.size == size(px(side), px(side)))
        .cloned()
        .collect()
}

#[gpui::test]
fn the_status_line_and_the_learn_banner_lead_with_an_icon(cx: &mut TestAppContext) {
    // The status line's text isn't recorded, only its Dismiss button: the
    // icon is the one Warning, on the button's line and left of it, at
    // the line's padding.
    let mut s = scenes::no_sequence(cx);
    let dismiss = s.element("button", "Dismiss").bounds;
    let icons = s.icons();
    let warning: Vec<_> = icons
        .iter()
        .filter(|i| i.icon == AppIcon::Warning)
        .collect();
    assert_eq!(warning.len(), 1, "{warning:?}");
    let w = warning[0];
    assert_eq!(w.bounds.size, size(px(SIZE), px(SIZE)));
    assert!(w.bounds.right() < dismiss.left(), "{w:?} {dismiss:?}");
    assert!((w.bounds.center().y - dismiss.center().y).abs() < px(1.));
    assert_eq!(w.bounds.left(), px(12.), "the line's padding");
    assert_eq!(w.color, Hsla::from(rgb(colors::warning())));

    let mut s = scenes::waiting_learn(cx);
    let text = s
        .elements()
        .into_iter()
        .find(|e| e.role == "text" && e.label.starts_with("Waiting for MIDI"))
        .expect("the banner's text");
    let icons = s.icons();
    let led = leading(&icons, text.bounds);
    assert_eq!(led.len(), 1, "{led:?}");
    assert_eq!(led[0].icon, AppIcon::MidiLearn);
    assert_eq!(led[0].bounds.size, size(px(SIZE), px(SIZE)));
    assert_eq!(
        led[0].color,
        Hsla::from(rgb(vizdaw_gpui::strip_palette::tokens().text_primary))
    );
}

/// Each empty state's icon is `PLACEHOLDER` square, in `text.secondary`,
/// centred over `title` and above it.
fn centred_over(s: &mut scenes::Setup, title: &str, icon: AppIcon) {
    let text = s.element("text", title).bounds;
    let icons = s.icons();
    let found = sized(&icons, icon, PLACEHOLDER);
    assert_eq!(found.len(), 1, "{title}: {found:?}");
    let i = &found[0];
    assert!(
        (i.bounds.center().x - text.center().x).abs() < px(0.5),
        "{title}: {i:?} over {text:?}"
    );
    assert!(i.bounds.bottom() <= text.top(), "{title}: {i:?} {text:?}");
    assert_eq!(i.color, Hsla::from(rgb(colors::dim())), "{title}");
}

#[gpui::test]
fn the_empty_states_show_their_icon(cx: &mut TestAppContext) {
    // "No Sequence" is recorded over the whole pane: the icon is inside
    // it and centred across it.
    let mut s = scenes::no_sequence(cx);
    let pane = s.element("text", "No Sequence").bounds;
    let icons = s.icons();
    let found = sized(&icons, AppIcon::List, PLACEHOLDER);
    assert_eq!(found.len(), 1, "{found:?}");
    let i = &found[0];
    assert!(pane.contains(&i.bounds.origin) && pane.contains(&i.bounds.bottom_right()));
    assert!((i.bounds.center().x - pane.center().x).abs() < px(0.5));
    assert_eq!(i.color, Hsla::from(rgb(colors::dim())));

    let mut s = scenes::empty_detail(cx);
    centred_over(&mut s, "No Editor Open", AppIcon::Split);
    let mut s = scenes::drum_empty(cx, false);
    centred_over(&mut s, "No MIDI or Instrument Tracks", AppIcon::DrumGrid);
    let mut s = scenes::drum_empty(cx, true);
    centred_over(&mut s, "Choose a Track", AppIcon::DrumGrid);
    let mut s = scenes::audio_editor(cx, false);
    centred_over(&mut s, "Audio Editor", AppIcon::Audio);
    let mut s = scenes::mixer_unavailable(cx);
    centred_over(&mut s, "Mixer Unavailable", AppIcon::Mixer);
}

#[gpui::test]
fn a_small_pane_still_shows_the_empty_text(cx: &mut TestAppContext) {
    let mut s = scenes::empty_detail(cx);
    let lowest = *vizdaw_app::editor::PaneSide::Bottom.size_range().start();
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = lowest));
    s.cx.run_until_parked();
    // Too low for the icon: the text stays.
    let icons = s.icons();
    assert!(sized(&icons, AppIcon::Split, PLACEHOLDER).is_empty());
    let title = s.element("text", "No Editor Open").bounds;
    let help = s
        .element("text", vizdaw_gpui::detail_pane::EMPTY_HELP)
        .bounds;
    // The pane is the lowest it can be; every line of the state is inside
    // the part of it that is left under the window's other rows.
    let pane = s.element("group", "Bottom Pane").bounds;
    assert_eq!(pane.size.height, px(lowest as f32));
    for (what, b) in [("title", title), ("help", help)] {
        assert!(
            b.top() >= pane.top() && b.bottom() <= pane.bottom(),
            "{what} {b:?} in {pane:?}"
        );
    }

    // Tall enough again: the icon is back, inside the pane.
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 456.));
    s.cx.run_until_parked();
    let pane = s.element("group", "Bottom Pane").bounds;
    let icons = s.icons();
    let found = sized(&icons, AppIcon::Split, PLACEHOLDER);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(pane.contains(&found[0].bounds.origin));
}

#[gpui::test]
fn a_track_header_shows_its_kind(cx: &mut TestAppContext) {
    let mut s = scenes::arrangement(cx);
    let icons = s.icons();
    let rows = s.elements();
    for (start, icon) in [
        ("Audio track, Vocals", AppIcon::AudioTrack),
        ("Instrument track, Pad", AppIcon::InstrumentTrack),
        ("MIDI track, Chords", AppIcon::MidiTrack),
    ] {
        let row = rows
            .iter()
            .find(|e| e.role == "button" && e.label.starts_with(start))
            .unwrap_or_else(|| panic!("no row {start:?}"));
        assert_eq!(holds(&icons, row), vec![icon], "{start}");
        let drawn = &scenes::icons_in(&icons, row.bounds)[0];
        // `track_headers::place::KIND`, from the row's corner.
        assert_eq!(
            drawn.bounds - row.bounds.origin,
            Bounds::new(point(px(8.), px(5.)), size(px(SIZE), px(SIZE))),
            "{start}"
        );
        assert_eq!(drawn.color, Hsla::from(rgb(colors::text())), "{start}");
    }
}

/// The lock is drawn before the name in the text colour, and everything the
/// header column says about locked and hidden tracks reads at 4.5:1 on
/// what is behind it, in all six themes.
#[gpui::test]
fn the_lock_reads_in_every_theme(cx: &mut TestAppContext) {
    use vizdaw_gpui::appearance::{composite, contrast, legend_on};
    use vizdaw_gpui::co_producer_mark::wash_alpha;
    use vizdaw_gpui::hidden_list::count_colours;
    use vizdaw_gpui::track_headers::{SELECTED_ALPHA, dimmed_arm_ink};
    let mut s = scenes::arrangement(cx);
    let mut lanes = s.fake.lanes_of(3);
    lanes[0].locked = true;
    s.fake.set_lanes(3, lanes);
    s.update_model(|d| {
        let mut next = d.snapshot().clone();
        next.version += 1;
        d.apply(next);
    });
    assert_eq!(themes().len(), 6);
    for t in themes() {
        scenes::use_theme(&mut s.cx.cx, &t.id);
        s.cx.refresh().unwrap();
        s.cx.run_until_parked();
        let id = &t.id;
        let icons = s.icons();
        let locks = icons.iter().filter(|i| i.icon == AppIcon::Locked);
        let locks: Vec<_> = locks.collect();
        assert_eq!(locks.len(), 1, "{id}");
        assert_eq!(locks[0].color, Hsla::from(rgb(t.text.primary.rgb)), "{id}");
        let (panel, list) = (t.surface.panel.rgb, t.surface.inset.rgb);
        let mut pairs = vec![
            ("a name in the list", t.text.primary.rgb, list),
            ("its heading", t.text.secondary.rgb, list),
            ("Show", t.text.primary.rgb, t.surface.raised.rgb),
        ];
        for open in [false, true] {
            let (fill, ink) = count_colours(open);
            pairs.push(("the count", ink, fill));
        }
        for fill in [t.state.solo.rgb, t.state.mute.rgb] {
            pairs.push(("S or M", legend_on(t, fill), fill));
        }
        for (selected, co) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut row = panel;
            if selected {
                row = composite(t.surface.selection.rgb, SELECTED_ALPHA, row);
            }
            if co {
                row = composite(t.accent.accent.rgb, wash_alpha(id), row);
            }
            pairs.push(("the lock", t.text.primary.rgb, row));
            let (fill, ink) = dimmed_arm_ink(selected, co);
            pairs.push(("R", ink, fill));
            let live = contrast(t.text.secondary.rgb, t.surface.raised.rgb);
            assert!(contrast(ink, fill) < live, "{id}: R is dimmed");
        }
        for (what, ink, fill) in pairs {
            let c = contrast(ink, fill);
            assert!(c >= 4.5, "{id}: {what} {ink:06x} on {fill:06x}: {c}");
        }
    }
}

#[gpui::test]
fn the_borrowed_roles_have_their_own_drawing(cx: &mut TestAppContext) {
    // The three track kinds on a header.
    let mut s = scenes::arrangement(cx);
    let icons = s.icons();
    let rows = s.elements();
    for (start, role) in [
        ("Audio track, Vocals", "track.audio"),
        ("Instrument track, Pad", "track.instrument"),
        ("MIDI track, Chords", "track.midi"),
    ] {
        let row = rows
            .iter()
            .find(|e| e.role == "button" && e.label.starts_with(start))
            .unwrap_or_else(|| panic!("no row {start:?}"));
        let held = scenes::icons_in(&icons, row.bounds);
        assert_eq!(held.len(), 1, "{start}");
        assert_eq!(held[0].icon.role(), role, "{start}");
    }
    // The Strip Chart's Modify.
    let mut s = scenes::editor(cx, DetailEditorKind::StripChart);
    let modify = s.element("button", "Modify");
    let held = scenes::icons_in(&s.icons(), modify.bounds);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].icon.role(), "tool.modify");
    // The Settings tabs.
    let (s, window) = scenes::settings(cx, SettingsTab::Appearance);
    let (elements, icons) = window
        .read_with(&s.cx, |v, _| {
            let r = v.registry().borrow();
            (r.elements().to_vec(), r.icons().to_vec())
        })
        .unwrap();
    for (tab, role) in [
        (SettingsTab::Editing, "settings.editing"),
        (SettingsTab::Recording, "settings.recording"),
        (SettingsTab::Automation, "settings.automation"),
        (SettingsTab::Plugins, "settings.plugins"),
        (SettingsTab::CoProducer, "app.co-producer"),
    ] {
        let el = elements
            .iter()
            .find(|e| e.role == "tab" && e.label == tab.label())
            .unwrap_or_else(|| panic!("no tab {tab:?}"));
        let held = scenes::icons_in(&icons, el.bounds);
        assert_eq!(held.len(), 1, "{tab:?}");
        assert_eq!(held[0].icon.role(), role, "{tab:?}");
    }
}

/// The one icon `button` holds, which is `icon`, `side` points square.
fn only(s: &mut scenes::Setup, role: &str, label: &str, icon: AppIcon, side: f32) -> DrawnIcon {
    let bounds = s.element(role, label).bounds;
    let held = scenes::icons_in(&s.icons(), bounds);
    assert_eq!(held.len(), 1, "{label}: {held:?}");
    assert_eq!(held[0].icon, icon, "{label}");
    assert_eq!(held[0].bounds.size, size(px(side), px(side)), "{label}");
    held[0].clone()
}

#[gpui::test]
fn the_strip_draws_its_icons(cx: &mut TestAppContext) {
    let k = vizdaw_gpui::strip_palette::tokens;
    let mut s = scenes::mix(cx);
    for menu in [
        "Add a send to Kick",
        "Output of Kick",
        "Automation of Kick",
        VcaStripLabels::MODE,
    ] {
        let face = s.element("menu", menu).bounds;
        let arrow = only(&mut s, "menu", menu, AppIcon::MenuDown, SMALL);
        // The face's border and padding.
        assert_eq!(face.right() - arrow.bounds.right(), px(5.), "{menu}");
        assert_eq!(arrow.color, Hsla::from(rgb(k().text_secondary)), "{menu}");
    }
    let on = "Bypass EQ of Kick";
    let eq = only(&mut s, "button", on, AppIcon::Eq, SIZE);
    assert_eq!(eq.color, Hsla::from(rgb(k().state_play)));
    let off = "Turn On EQ of Snare";
    let eq = only(&mut s, "button", off, AppIcon::Eq, SIZE);
    assert_eq!(eq.color, Hsla::from(rgb(colors::disabled())));
    for button in [on, off] {
        assert_eq!(s.element("button", button).bounds.size.width, px(24.));
    }
    // Only a strip without sends has the plus.
    assert!(s.find("button", "New bus fed by Kick").is_none());
    let plus = only(
        &mut s,
        "button",
        "New bus fed by Snare",
        AppIcon::AddBus,
        SIZE,
    );
    assert_eq!(plus.color, Hsla::from(rgb(k().text_secondary)));
}

#[gpui::test]
fn new_sequence_draws_its_icon(cx: &mut TestAppContext) {
    let mut s = scenes::sequences(cx);
    all_draw(
        &mut s,
        vizdaw_app::sequences::NEW_SEQUENCE,
        AppIcon::SequenceNew,
        1,
    );
    let b = s.element("button", vizdaw_app::sequences::NEW_SEQUENCE);
    assert_eq!(holds(&s.icons(), &b), vec![AppIcon::SequenceNew]);
}

#[gpui::test]
fn the_mixer_bar_and_sends_draw_their_icons(cx: &mut TestAppContext) {
    use vizdaw_gpui::mixer_bar_menus::{ADD_TRACK, INSTRUMENTS};
    use vizdaw_gpui::mixer_view::ADD_BUS;
    let mut s = scenes::mix(cx);
    leads(&mut s, ADD_BUS, AppIcon::AddBus);
    leads(&mut s, INSTRUMENTS, AppIcon::Instruments);
    // The Instruments menu's chevron is still a character after the text.
    assert_eq!(
        holds(&s.icons(), &s.element("button", INSTRUMENTS)),
        vec![AppIcon::Instruments]
    );
    assert_eq!(
        holds(&s.icons(), &s.element("button", ADD_BUS)),
        vec![AppIcon::AddBus]
    );
    assert!(
        holds(&s.icons(), &s.element("button", ADD_TRACK)).is_empty(),
        "+ Add Track stays text"
    );
    // Every strip without a send has its "New bus fed by" button.
    let mut fed = 0;
    for strip in ["Kick", "Snare", "Bass", "Synth"] {
        let label = format!("New bus fed by {strip}");
        if let Some(b) = s.find("button", &label) {
            fed += 1;
            let icons = s.icons();
            assert_eq!(holds(&icons, &b), vec![AppIcon::AddBus], "{label}");
        }
    }
    assert!(fed >= 1, "at least one strip offers a new bus");
}

/// The input row's monitor button is its mode's icon, read from the lane.
#[gpui::test]
fn the_input_row_monitor_shows_its_mode(cx: &mut TestAppContext) {
    use vizdaw_app::lane_inputs::monitor_help;
    use vizdaw_ffi::edit::MonitorModeRow as M;
    let f = mixer_fake();
    let mut groove = lane_row(30, "Groove", false);
    groove.audio_out = Some(1);
    f.set_lanes(3, vec![groove]);
    f.edit_mixer(|m| {
        let mut a1 = strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 });
        a1.kind_label = "Audio: Out 1".into();
        m.strips.insert(0, a1);
    });
    let mut s = scenes::document(cx, f);
    s.run_menu("ui.view_mix");
    let label = |mode| format!("Groove: {}", monitor_help(mode));
    for (mode, icon, value) in [
        (M::Auto, AppIcon::MonitorAuto, "on"),
        (M::Input, AppIcon::MonitorInput, "on"),
        (M::Off, AppIcon::MonitorOff, "off"),
    ] {
        let b = s.element("button", &label(mode));
        assert_eq!(holds(&s.icons(), &b), vec![icon], "{mode:?}");
        assert_eq!(b.value.as_deref(), Some(value), "{mode:?}");
        assert_eq!(b.bounds.size.width, px(24.), "{mode:?}");
        s.click("button", &label(mode));
    }
    // The strip's "Input monitor" keeps its letter and draws no icon.
    let i = s.element("button", "Input monitor Audio 1");
    assert!(holds(&s.icons(), &i).is_empty());
}

/// The titles of the open menu's items that hold a check mark, which are
/// the items the tree says are chosen: each has one, `SMALL`, at the
/// item's left, and no other is drawn.
fn checked(s: &mut scenes::Setup) -> Vec<String> {
    let icons = s.icons();
    let checks = sized(&icons, AppIcon::Confirm, SMALL);
    let items: Vec<_> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .collect();
    assert!(items.len() > 1, "{items:?}");
    let mut held = vec![];
    for item in &items {
        let marks = scenes::icons_in(&checks, item.bounds);
        assert_eq!(marks.len(), usize::from(item.selected), "{}", item.label);
        if let [mark] = &marks[..] {
            // Within the item's padding, where its title starts.
            let left = mark.bounds.left() - item.bounds.left();
            assert_eq!(left, px(12.), "{}", item.label);
            assert_eq!(mark.color, Hsla::from(rgb(colors::text())));
            held.push(item.label.clone());
        }
    }
    let all = icons.iter().filter(|i| i.icon == AppIcon::Confirm).count();
    assert_eq!(all, held.len(), "{icons:?}");
    held
}

#[gpui::test]
fn a_chosen_menu_item_has_a_check(cx: &mut TestAppContext) {
    let mut s = scenes::mix(cx);
    s.click("menu", "Automation of Kick");
    assert_eq!(checked(&mut s), ["Read"]);
    s.click("menuitem", "Latch");
    s.click("menu", "Automation of Kick");
    assert_eq!(checked(&mut s), ["Latch"], "it goes with the choice");
    s.click("menuitem", "Latch");
    s.click("menu", VcaStripLabels::MODE);
    assert_eq!(checked(&mut s), ["Read"]);

    // A strip's input picker, and the track header's destination picker
    // on the same list.
    let f = synth_fake();
    let mut groove = lane_row(30, "Groove", false);
    groove.audio_out = Some(1);
    groove.input = Some(LaneInputRow::Audio {
        first: 1,
        stereo: false,
        return_of: None,
    });
    let mut chords = lane_row(31, "Chords", false);
    chords.midi_dest = Some(7);
    f.set_lanes(3, vec![groove, chords]);
    f.set_mixer(MixerSnapshot {
        version: 0,
        strips: vec![
            strip_row(2, "Audio 1", StripKindRow::AudioPath { path: 1 }),
            strip_row(0, "Master", StripKindRow::Master),
        ],
        buses: vec![],
        groups: vec![],
        vcas: vec![],
    });
    let mut s = scenes::document(cx, f);
    s.click("menu", "Destination of Chords");
    // The destination, and its MPE zone under their own title.
    assert_eq!(checked(&mut s), ["Fake Synth", "Off"]);
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    s.run_menu("ui.view_mix");
    s.click("menu", "Input of Groove");
    assert_eq!(checked(&mut s), ["In 2"]);
}

#[gpui::test]
fn remove_and_notice_icons(cx: &mut TestAppContext) {
    let secondary = || Hsla::from(rgb(vizdaw_gpui::strip_palette::tokens().text_secondary));
    let f = mixer_fake();
    f.set_destinations(vec![ext_dest(7, "Rack", MidiMixRow::default())]);
    let mut keys = lane_row(31, "Keys", false);
    keys.midi_dest = Some(7);
    keys.input_fx = vec![InputFxRow {
        kind: InputFxKindRow::Transpose { semitones: 12 },
        bypass: false,
    }];
    f.set_lanes(3, vec![keys]);
    let mut s = scenes::document(cx, f);
    s.run_menu("ui.view_mix");
    s.click("button", "Transpose, +12");
    // The popover may lie over the strips' own icons.
    let remove = s.element("button", "Remove Transpose").bounds;
    let found = sized(&scenes::icons_in(&s.icons(), remove), AppIcon::Remove, SIZE);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].bounds.center(), remove.center());
    assert_eq!(found[0].color, secondary());

    let (s, panel) = scenes::modify_panel(cx);
    let (elements, icons) = panel
        .read_with(&s.cx, |v, _| {
            let r = v.registry().borrow();
            (r.elements().to_vec(), r.icons().to_vec())
        })
        .unwrap();
    let find = |role: &str, label: &str| {
        elements
            .iter()
            .find(|e| e.role == role && e.label == label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {elements:#?}"))
    };
    let remove = find("button", "Remove Condition");
    assert_eq!(holds(&icons, remove), vec![AppIcon::Remove]);
    let removes = sized(&icons, AppIcon::Remove, SIZE);
    assert_eq!(removes[0].color, secondary());
    let notice = find("text", DroppedAxis::Vertical.message());
    let infos = sized(&icons, AppIcon::Info, SIZE);
    assert_eq!(infos.len(), 1, "{infos:?}");
    assert_eq!(infos[0].color, secondary());
    // The line's padding; the text follows the icon in the same element.
    assert_eq!(infos[0].bounds.left() - notice.bounds.left(), px(8.));
    assert!(notice.bounds.contains(&infos[0].bounds.center()));
}

/// The sheet's line that starts with `start`.
fn line(s: &mut scenes::Setup, start: &str) -> Bounds<Pixels> {
    let all = s.elements();
    all.iter()
        .find(|e| e.role == "text" && e.label.starts_with(start))
        .unwrap_or_else(|| panic!("no line {start:?} in {all:#?}"))
        .bounds
}

/// The sheet's line that starts with `start` is led by `icon` alone, in
/// `colour`, beside the text's first line.
fn led_by(s: &mut scenes::Setup, start: &str, icon: AppIcon, colour: u32) {
    let text = line(s, start);
    let sheet = s
        .elements()
        .into_iter()
        .rfind(|e| e.role == "sheet")
        .expect("a sheet")
        .bounds;
    let led = scenes::icons_in(&leading(&s.icons(), text), sheet);
    assert_eq!(led.len(), 1, "{start:?}: {led:?}");
    let i = &led[0];
    assert_eq!(i.icon, icon, "{start:?}");
    assert_eq!(i.bounds.size, size(px(SIZE), px(SIZE)), "{start:?}");
    assert_eq!(i.color, Hsla::from(rgb(colour)), "{start:?}");
    assert_eq!(text.left() - i.bounds.right(), px(8.), "{start:?}: {i:?}");
    // The sheet's text line is 22 points high and the notes' 19.
    let middle = i.bounds.center().y - text.top();
    assert!(
        middle > px(8.) && middle < px(13.),
        "{start:?}: {middle:?} below the top of {text:?}"
    );
}

/// Runs a File menu item that shows a sheet.
fn file(s: &mut scenes::Setup, id: &str) {
    s.cx.dispatch_action(FileCommand { id: id.into() });
    s.cx.run_until_parked();
}

/// Esc in the sheet shown.
fn escape(s: &mut scenes::Setup) {
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert!(s.elements().iter().all(|e| e.role != "sheet"));
}

/// A refusal long enough for two lines in every sheet.
fn refused() -> VizError {
    VizError::Model {
        message: "Refused, ".repeat(16),
    }
}

#[gpui::test]
fn a_sheets_warning_and_error_lead_with_an_icon(cx: &mut TestAppContext) {
    let f = demo_fake();
    f.set_bounce_check(BounceCheckRow {
        external_lanes: 1,
        frames: 48_000,
        files: vec![],
        warning: Some("1 lane plays external MIDI".into()),
    });
    f.set_call_error("bounce", Some(refused()));
    let mut s = scenes::document(cx, f);
    file(&mut s, "file.bounce");
    s.update_model(|d| d.start_bounce(None, false));
    led_by(&mut s, "1 lane plays", AppIcon::Warning, colors::warning());
    led_by(&mut s, "Refused", AppIcon::Fault, colors::error());
    assert!(line(&mut s, "Refused").size.height > px(40.), "it wraps");

    let f = mixer_fake();
    let nothing = ReportRow {
        summary: String::new(),
        items: vec![],
    };
    f.set_for_daw_check(ForDawCheckRow {
        report: nothing.clone(),
        folder: "Song".into(),
        files: vec![],
        strips: vec![2],
        start: "Every file starts at bar 1.".into(),
        frames: 44_100,
        warning: Some("One track plays external MIDI.".into()),
    });
    for check in [
        "export_dawproject_check",
        "export_aaf_check",
        "export_midi_check",
    ] {
        f.set_check_report(check, nothing.clone());
    }
    for call in [
        "export_for_daw",
        "export_dawproject",
        "export_aaf",
        "export_midi",
    ] {
        f.set_call_error(call, Some(refused()));
    }
    let mut s = scenes::document(cx, f);
    file(&mut s, "file.export_for_daw");
    s.update_model(|d| d.start_for_daw("/tmp"));
    led_by(&mut s, "One track", AppIcon::Warning, colors::warning());
    led_by(&mut s, "Refused", AppIcon::Fault, colors::error());
    escape(&mut s);
    file(&mut s, "file.export_dawproject");
    s.update_model(|d| d.start_dawproject("/tmp/Song.dawproject", false));
    led_by(&mut s, "Refused", AppIcon::Fault, colors::error());
    escape(&mut s);
    file(&mut s, "file.export_aaf");
    s.update_model(|d| d.start_aaf_export("/tmp"));
    led_by(&mut s, "Refused", AppIcon::Fault, colors::error());
    escape(&mut s);
    file(&mut s, "file.export_midi");
    s.update_model(|d| d.start_midi_export("/tmp/Song.mid", true));
    led_by(&mut s, "Refused", AppIcon::Fault, colors::error());
}

#[gpui::test]
fn a_merge_warns_with_an_icon(cx: &mut TestAppContext) {
    let f = demo_fake();
    let lines = vec!["Drums: level changed in both".to_owned()];
    f.script_job(JobScript::done().merge(MergePreviewRow {
        applied: 1,
        kept: 0,
        added: 0,
        removed: 0,
        conflicts: 1,
        conflict_lines: lines,
        summary: "Merged".into(),
        export_id: "1".into(),
        exported_at: 1_800_000_000,
    }));
    f.set_call_error("confirm_merge", Some(refused()));
    let mut s = scenes::document(cx, f);
    let info = DawprojectInfoRow {
        sample_rate: 48_000,
        tracks: 2,
        audio_files: 0,
        from_vizdaw: true,
        export_id: Some("1".into()),
        project_id: None,
    };
    s.update_model(|d| d.begin_merge("/tmp/Back.dawproject", info));
    s.update_model(|d| d.poll_jobs());
    s.update_model(|d| d.confirm_merge());
    led_by(&mut s, "Drums", AppIcon::Warning, colors::warning());
    // Swift's: not the other sheets' Fault. The text takes the row's
    // colour, as the icon does.
    led_by(&mut s, "Refused", AppIcon::Warning, colors::warning());
}

#[gpui::test]
fn the_stems_notes_lead_with_an_icon(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    let stems = StemsInfoRow {
        song: "Test Song".into(),
        sample_rate: 44_100,
        tracks: vec![StemTrackRow {
            name: "Vocals".into(),
            audio: true,
            midi: true,
            problem: Some("Vocals: unreadable".into()),
        }],
        tempo_low: Some(120.),
        tempo_high: Some(120.),
        downbeat: 0,
        beat_seconds: vec![0., 0.5],
        warnings: vec!["No chords were found. ".repeat(8)],
    };
    core.set_stems_info("/tmp/Stems", stems);
    let mut s = scenes::document_over(cx, core, demo_fake());
    s.app.update(&mut s.cx, |a, cx| {
        a.store.begin_stems_import("/tmp/Stems");
        cx.notify();
    });
    s.cx.run_until_parked();
    led_by(
        &mut s,
        "Vocals: unreadable",
        AppIcon::Fault,
        colors::error(),
    );
    led_by(&mut s, "No chords", AppIcon::Warning, colors::warning());
}

#[gpui::test]
fn the_report_and_the_pool_warn_with_an_icon(cx: &mut TestAppContext) {
    // The demo with an offline item opens with the Relink sheet.
    let mut s = scenes::document(cx, media_fake());
    let name = line(&mut s, "pad");
    let sheet = s.element("sheet", vizdaw_app::relink::TITLE).bounds;
    let led = scenes::icons_in(&s.icons(), sheet);
    let led: Vec<_> = led
        .iter()
        .filter(|i| i.icon == AppIcon::Warning && i.bounds.right() <= name.left())
        .collect();
    assert_eq!(led.len(), 1, "{led:?}");
    assert_eq!(led[0].bounds.size, size(px(SIZE), px(SIZE)));
    assert_eq!(led[0].color, Hsla::from(rgb(colors::warning())));
    // Centred on the row's two lines.
    let locate = s.element("button", "Locate pad").bounds;
    assert!((led[0].bounds.center().y - locate.center().y).abs() <= px(0.5));
    escape(&mut s);

    s.update_model(|d| {
        d.update_layout(|l| {
            let right = &mut l.views.current_mut().right;
            right.view = PaneView::MediaPool;
            right.shown = true;
        })
    });
    let warnings = sized(&s.icons(), AppIcon::Warning, SIZE);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let offline = line(&mut s, "Offline: ");
    assert_eq!(warnings[0].bounds.left(), offline.left());
    assert!(offline.contains(&warnings[0].bounds.center()));
    let k = vizdaw_gpui::strip_palette::tokens();
    assert_eq!(warnings[0].color, Hsla::from(rgb(k.state_warning)));

    let item = |kind, what: &str| ReportItemRow {
        kind,
        what: what.into(),
        count: 1,
        details: vec![],
    };
    s.update_model(|d| {
        d.show_report(ReportRow {
            summary: "Merged".into(),
            items: vec![
                item(ReportKindRow::Changed, "Tempo"),
                item(ReportKindRow::Conflict, "Drums: level changed in both"),
            ],
        })
    });
    let icons = s.icons();
    let heading = s.element("disclosure", "Conflicts, 1");
    assert_eq!(holds(&icons, &heading), vec![AppIcon::Warning]);
    let i = &scenes::icons_in(&icons, heading.bounds)[0];
    assert_eq!(i.bounds.size, size(px(SIZE), px(SIZE)));
    assert_eq!(i.color, Hsla::from(rgb(colors::warning())));
    assert!((i.bounds.center().y - heading.bounds.center().y).abs() <= px(0.5));
    let other = s.element("disclosure", "Changed, 1");
    assert_eq!(holds(&icons, &other), vec![]);
}

#[gpui::test]
fn the_chosen_command_has_a_check(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, demo_fake());
    s.set_bar("cluster,command:window.mixer");
    s.run_menu("ui.customize_transport");
    s.click("chip", "Command Button: Mixer");
    s.click("textfield", "Search Commands");
    s.cx.simulate_input("window");
    s.cx.run_until_parked();
    let rows: Vec<_> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "button" && e.label.ends_with(", Window"))
        .collect();
    assert!(rows.len() > 1, "{rows:?}");
    let icons = s.icons();
    let check = only(&mut s, "button", "Mixer, Window", AppIcon::Confirm, SIZE);
    assert_eq!(check.color, Hsla::from(rgb(colors::accent())));
    for row in &rows {
        let count = usize::from(row.selected);
        assert_eq!(holds(&icons, row).len(), count, "{}", row.label);
    }
}

/// The tab strip's padding and border under its last row.
const UNDER_THE_TABS: f32 = 5.;

#[gpui::test]
fn every_settings_tab_has_its_icon(cx: &mut TestAppContext) {
    use AppIcon::*;
    // Each tab's icon, and the height its content had before the icons
    // (measured at 5619f0ac, where the tabs took two rows everywhere).
    // Co-Producer's gave up the strip's 36 points, so its window is no
    // higher than it was; `tests/settings_co_producer.rs` has that its
    // content fits.
    let before = [
        (SettingsTab::Appearance, SettingsAppearance, 301.),
        (SettingsTab::Editing, SettingsEditing, 601.),
        (SettingsTab::Keys, SettingsKeys, 521.),
        (SettingsTab::Audio, SettingsAudio, 661.),
        (SettingsTab::Recording, SettingsRecording, 471.),
        (SettingsTab::Automation, SettingsAutomation, 301.),
        (SettingsTab::Surfaces, SettingsSurfaces, 421.),
        (SettingsTab::Plugins, SettingsPlugins, 471.),
        (SettingsTab::CoProducer, SettingsCoProducer, 761. - 36.),
    ];
    assert_eq!(before.map(|b| b.0), SettingsTab::ALL);
    for (shown, _, content) in before {
        let (s, window) = scenes::settings(cx, shown);
        let (elements, icons) = window
            .read_with(&s.cx, |v, _| {
                let r = v.registry().borrow();
                (r.elements().to_vec(), r.icons().to_vec())
            })
            .unwrap();
        let tabs: Vec<_> = elements.iter().filter(|e| e.role == "tab").collect();
        assert_eq!(tabs.len(), before.len(), "{shown:?}");
        for (i, (tab, (of, icon, _))) in tabs.iter().zip(before).enumerate() {
            let at = format!("{of:?} on {shown:?}");
            assert_eq!(tab.label, of.label(), "{at}");
            assert_eq!(tab.path, vec![0, i as u32], "{at}");
            assert_eq!(tab.selected, of == shown, "{at}");
            assert_eq!(holds(&icons, tab), vec![icon], "{at}");
            let drawn = &scenes::icons_in(&icons, tab.bounds)[0];
            assert_eq!(drawn.bounds.size, size(px(SIZE), px(SIZE)), "{at}");
            assert_eq!(drawn.bounds.center().x, tab.bounds.center().x, "{at}");
            // The tab's padding; the label's line is under it.
            assert_eq!(drawn.bounds.top() - tab.bounds.top(), px(4.), "{at}");
            assert!(
                tab.bounds.bottom() - drawn.bounds.bottom() > px(20.),
                "{at}"
            );
        }
        let mut rows: Vec<_> = tabs.iter().map(|e| e.bounds.top()).collect();
        rows.dedup();
        assert_eq!(rows.len(), 2, "{shown:?}");
        let mut window = VisualTestContext::from_window(window.into(), &s.cx);
        let height = window.update(|w, _| w.viewport_size().height);
        let left = f32::from(height - tabs[tabs.len() - 1].bounds.bottom()) - UNDER_THE_TABS;
        assert!(left >= content, "{shown:?}: {left} of {content}");
    }
}

/// Every `.rs` file under `src` of this crate and of `vizdaw-app`.
fn source_files() -> Vec<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![root.join("src"), root.join("../vizdaw-app/src")];
    let mut files = Vec::new();
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                files.push(p);
            }
        }
    }
    files.sort();
    files
}

/// The text of a line without its comment.
fn code_of(line: &str) -> &str {
    line.split("//").next().unwrap()
}

/// The stand-in glyphs the icons replaced (Swift
/// `theAppUsesNoSystemSymbols`): the transport and pane arrows, squares
/// and dots, the warning sign, the close and check marks, the clock, the
/// note signs and the circled letters.
const STAND_INS: [u32; 21] = [
    0x25C0, 0x25B6, 0x25A0, 0x25CF, 0x25E7, 0x2B13, 0x25E8, 0x2304, 0x2715, 0x2716, 0x26A0, 0x2298,
    0x23F1, 0x223F, 0x266A, 0x266B, 0x2296, 0x24D8, 0x25BF, 0x25B5, 0x25B4,
];

/// A stand-in that stays, by file and exact text. Each is part of an
/// accessible name, which Swift also wrote as text.
const STAY_TEXT: [(&str, &str, &str); 3] = [
    (
        "vizdaw-app/src/stems.rs",
        "\"\\u{25C0} beat\"",
        "the stems sheet's \"◀ beat\" button label, an accessible name",
    ),
    (
        "vizdaw-app/src/stems.rs",
        "\"beat \\u{25B6}\"",
        "the stems sheet's \"beat ▶\" button label, an accessible name",
    ),
    (
        "vizdaw-app/src/references.rs",
        "\"◀ {}\"",
        "the \"◀ Song\" button's accessible name",
    ),
];

/// The stand-ins a code line holds, as a character or as an escape in
/// either case, once the allowed texts are taken out. Records which
/// allowed texts it used.
fn stand_ins_in(file: &str, code: &str, used: &mut Vec<usize>) -> Vec<u32> {
    let mut code = code.to_owned();
    for (n, (path, text, _)) in STAY_TEXT.iter().enumerate() {
        if file.ends_with(path) && code.contains(text) {
            code = code.replace(text, "");
            used.push(n);
        }
    }
    let mut found: Vec<u32> = code
        .chars()
        .map(|c| c as u32)
        .filter(|c| STAND_INS.contains(c))
        .collect();
    let lower = code.to_lowercase();
    for (at, _) in lower.match_indices("\\u{") {
        let hex: String = lower[at + 3..]
            .chars()
            .take_while(|c| *c != '}')
            .filter(|c| *c != '_')
            .collect();
        if let Ok(c) = u32::from_str_radix(&hex, 16)
            && STAND_INS.contains(&c)
        {
            found.push(c);
        }
    }
    found
}

#[test]
fn no_source_file_draws_a_stand_in_glyph() {
    let mut hits = Vec::new();
    let mut used = Vec::new();
    for f in source_files() {
        let name = f
            .to_string_lossy()
            .replace('\\', "/")
            .replace("vizdaw-gpui/../", "");
        let name = name.rsplit("crates/").next().unwrap().to_owned();
        let text = std::fs::read_to_string(&f).unwrap();
        for (n, line) in text.lines().enumerate() {
            for c in stand_ins_in(&name, code_of(line), &mut used) {
                hits.push(format!("{name}:{}: U+{c:04X}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "a stand-in glyph is back:\n{}",
        hits.join("\n")
    );
    for (n, (path, text, why)) in STAY_TEXT.iter().enumerate() {
        assert!(
            used.contains(&n),
            "the exception for {text} in {path} ({why}) matches nothing: take it out"
        );
    }
}

/// The cases only `of_track`, `of_tool`, `of_shape`, `of_curve`,
/// `of_wave`, `of_record_mode` and `of_monitor` (in `app_icon.rs`) name; every
/// other case is named where it is drawn, `command_icon`,
/// `SettingsTab::icon` and the Drum Grid's own tools included.
const DRAWN_THROUGH: [(AppIcon, &str); 23] = [
    (AppIcon::AudioTrack, "AppIcon::of_track"),
    (AppIcon::InstrumentTrack, "AppIcon::of_track"),
    (AppIcon::MidiTrack, "AppIcon::of_track"),
    (AppIcon::Arrow, "AppIcon::of_tool"),
    (AppIcon::SplitTool, "AppIcon::of_tool"),
    (AppIcon::ShapeStraight, "AppIcon::of_shape"),
    (AppIcon::ShapeCurved, "AppIcon::of_shape"),
    (AppIcon::ShapeFlat, "AppIcon::of_shape"),
    (AppIcon::ShapeFree, "AppIcon::of_shape"),
    (AppIcon::ShapeRandom, "AppIcon::of_shape"),
    (AppIcon::ShapeOscillator, "AppIcon::of_shape"),
    (AppIcon::CurveStraight, "AppIcon::of_curve"),
    (AppIcon::CurveEaseIn, "AppIcon::of_curve"),
    (AppIcon::CurveEaseOut, "AppIcon::of_curve"),
    (AppIcon::CurveSCurve, "AppIcon::of_curve"),
    (AppIcon::WaveSine, "AppIcon::of_wave"),
    (AppIcon::WaveSquare, "AppIcon::of_wave"),
    (AppIcon::WaveTriangle, "AppIcon::of_wave"),
    (AppIcon::WaveSaw, "AppIcon::of_wave"),
    (AppIcon::RecordReplace, "AppIcon::of_record_mode"),
    (AppIcon::MonitorAuto, "AppIcon::of_monitor"),
    (AppIcon::MonitorInput, "AppIcon::of_monitor"),
    (AppIcon::MonitorOff, "AppIcon::of_monitor"),
];

/// Whether `AppIcon::<name>` stands in the code of the sources outside
/// `app_icon.rs`, followed by a character that is not part of a word
/// (`Add` is also the start of `AddRow`).
fn named_in_sources(name: &str, sources: &[String]) -> bool {
    let needle = format!("AppIcon::{name}");
    sources.iter().any(|text| {
        text.lines().any(|line| {
            let code = code_of(line);
            code.match_indices(&needle).any(|(at, _)| {
                !code[at + needle.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        })
    })
}

#[test]
fn every_icon_is_drawn_somewhere() {
    let sources: Vec<String> = source_files()
        .into_iter()
        .filter(|f| !f.ends_with("app_icon.rs"))
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    let mut never = Vec::new();
    for &icon in AppIcon::ALL {
        let name = format!("{icon:?}");
        let through = DRAWN_THROUGH.iter().find(|(i, _)| *i == icon);
        match (named_in_sources(&name, &sources), through) {
            (false, None) => never.push(name),
            (true, Some((_, by))) => {
                panic!("{name} is named where it is drawn: take it out of the list ({by})")
            }
            _ => {}
        }
    }
    assert!(never.is_empty(), "no source file draws: {never:?}");
    // The list is true: each of the functions it names does map its cases.
    for (icon, by) in DRAWN_THROUGH {
        let drawn = match by {
            "AppIcon::of_track" => [
                vizdaw_ffi::tracks::TrackKindRow::Audio,
                vizdaw_ffi::tracks::TrackKindRow::Instrument,
                vizdaw_ffi::tracks::TrackKindRow::Midi,
            ]
            .map(AppIcon::of_track)
            .contains(&icon),
            "AppIcon::of_shape" => ShapeKind::ALL.map(AppIcon::of_shape).contains(&icon),
            "AppIcon::of_curve" => CurveKind::ALL.map(AppIcon::of_curve).contains(&icon),
            "AppIcon::of_wave" => WaveKind::ALL.map(AppIcon::of_wave).contains(&icon),
            "AppIcon::of_record_mode" => [false, true].map(AppIcon::of_record_mode).contains(&icon),
            "AppIcon::of_monitor" => {
                use vizdaw_ffi::edit::MonitorModeRow as M;
                [M::Auto, M::Input, M::Off]
                    .map(AppIcon::of_monitor)
                    .contains(&icon)
            }
            _ => Tool::ALL.map(AppIcon::of_tool).contains(&icon),
        };
        assert!(drawn, "{icon:?} is not drawn by {by}");
    }
}

/// A chosen tool, an on Loop and a shown pane's toggle draw their icon in
/// the ink on the accent (`accent.onAccent`); the others in the text
/// colour, in every theme.
#[gpui::test]
fn a_chosen_button_draws_its_icon_in_the_ink(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, demo_fake());
    s.set_bar("cluster,loop,panes");
    for t in themes() {
        s.app.update(&mut s.cx, |a, cx| a.set_theme(&t.id, cx));
        s.cx.run_until_parked();
        let ink = Hsla::from(rgb(t.accent.on_accent.rgb));
        let text = Hsla::from(rgb(t.text.primary.rgb));
        assert_eq!(colour_of(&mut s, "Loop", AppIcon::Loop), text, "{}", t.id);
        s.click("button", "Loop");
        assert_eq!(colour_of(&mut s, "Loop", AppIcon::Loop), ink, "{}", t.id);
        s.click("button", "Loop");
        for (label, icon) in [
            ("Left Pane", AppIcon::LeftPane),
            ("Bottom Pane", AppIcon::BottomPane),
            ("Right Pane", AppIcon::RightPane),
        ] {
            let shown = s.element("button", label).value.as_deref() == Some("on");
            let want = if shown { ink } else { text };
            assert_eq!(colour_of(&mut s, label, icon), want, "{} {label}", t.id);
        }
    }
    let mut s = scenes::arrangement(cx);
    s.app.update(&mut s.cx, |a, cx| a.set_theme("console", cx));
    s.cx.run_until_parked();
    let t = current();
    let ink = Hsla::from(rgb(t.accent.on_accent.rgb));
    let text = Hsla::from(rgb(t.text.primary.rgb));
    assert!(s.element("button", "Arrow").selected);
    assert_eq!(colour_of(&mut s, "Arrow", AppIcon::Arrow), ink);
    assert_eq!(colour_of(&mut s, "Pencil", AppIcon::Pencil), text);
}

/// Every menu row's label, its picture (a 16 point icon whose centre is in
/// the row, the last drawn: the menu is over what lies behind it) and
/// that picture's colour.
fn rows_icons(
    elements: &[vizdaw_gpui::registry::Element],
    icons: &[DrawnIcon],
) -> Vec<(String, Option<AppIcon>, Hsla)> {
    elements
        .iter()
        .filter(|e| e.role == "menuitem")
        .map(|e| {
            let pic = scenes::icons_in(icons, e.bounds)
                .into_iter()
                .rfind(|i| i.bounds.size == size(px(SIZE), px(SIZE)));
            (
                e.label.clone(),
                pic.as_ref().map(|p| p.icon),
                pic.map_or(Hsla::default(), |p| p.color),
            )
        })
        .collect()
}

fn menu_icons(s: &mut scenes::Setup) -> Vec<(String, Option<AppIcon>, Hsla)> {
    let (elements, icons) = (s.elements(), s.icons());
    rows_icons(&elements, &icons)
}

/// The open menu's items, which hold exactly `kinds`' pictures, titled as
/// they are, with `chosen` the one that is selected.
fn shows_pictures(
    s: &mut scenes::Setup,
    titles: &[&str],
    pictures: &[AppIcon],
    chosen: &str,
    what: &str,
) {
    let rows = menu_icons(s);
    let got: Vec<(&str, Option<AppIcon>)> = rows.iter().map(|r| (&r.0[..], r.1)).collect();
    let want: Vec<(&str, Option<AppIcon>)> = titles
        .iter()
        .zip(pictures)
        .map(|(t, p)| (*t, Some(*p)))
        .collect();
    assert_eq!(got, want, "{what}");
    let items: Vec<_> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .collect();
    let selected: Vec<&str> = items
        .iter()
        .filter(|e| e.selected)
        .map(|e| &e.label[..])
        .collect();
    assert_eq!(selected, [chosen], "{what}");
    let icons = s.icons();
    for item in &items {
        let pic = scenes::icons_in(&icons, item.bounds)
            .into_iter()
            .rfind(|i| i.bounds.size == size(px(SIZE), px(SIZE)))
            .unwrap();
        // Right of the check column, left of the title.
        assert!(
            pic.bounds.left() >= item.bounds.left() + px(12. + 12.),
            "{what}"
        );
        assert!(pic.bounds.right() <= item.bounds.right(), "{what}");
    }
}

#[gpui::test]
fn the_shape_menus_show_their_pictures(cx: &mut TestAppContext) {
    let mut s = scenes::editor(cx, DetailEditorKind::StripChart);
    s.click("button", "Modify");
    let shapes = ShapeKind::ALL;
    let titles = shapes.map(ShapeKind::title);
    let pictures = shapes.map(AppIcon::of_shape);
    s.click("menu", "Shape");
    shows_pictures(&mut s, &titles, &pictures, "Straight", "Shape");
    escape(&mut s);
    s.update_model(|d| d.update_strip_settings(|v| v.shape = ShapeKind::Curved));
    let titles = LineCurve::ALL.map(LineCurve::title);
    let pictures = LineCurve::ALL.map(AppIcon::of_line_curve);
    s.click("menu", "Curve");
    let chosen = s.model(|d| d.strip_settings().curve.title());
    shows_pictures(&mut s, &titles, &pictures, chosen, "Curve");
    escape(&mut s);
    s.update_model(|d| d.update_strip_settings(|v| v.shape = ShapeKind::Oscillator));
    let titles = WaveKind::ALL.map(WaveKind::title);
    let pictures = WaveKind::ALL.map(AppIcon::of_wave);
    s.click("menu", "Wave");
    shows_pictures(&mut s, &titles, &pictures, "Sine", "Wave");
}

/// The Select and Modify panel's click on `role` `label`.
fn panel_click(
    s: &scenes::Setup,
    panel: &gpui::WindowHandle<vizdaw_gpui::modify_panel::ModifyPanel>,
    role: &str,
    label: &str,
) {
    let at = panel
        .read_with(&s.cx, |v, _| {
            v.registry()
                .borrow()
                .elements()
                .iter()
                .find(|e| e.role == role && e.label == label)
                .unwrap_or_else(|| panic!("no {role} {label:?}"))
                .bounds
                .center()
        })
        .unwrap();
    let mut pcx = VisualTestContext::from_window((*panel).into(), &s.cx.cx);
    pcx.simulate_click(at, gpui::Modifiers::none());
    pcx.run_until_parked();
}

fn panel_menu(
    s: &scenes::Setup,
    panel: &gpui::WindowHandle<vizdaw_gpui::modify_panel::ModifyPanel>,
) -> (Vec<vizdaw_gpui::registry::Element>, Vec<DrawnIcon>) {
    panel
        .read_with(&s.cx, |v, _| {
            let r = v.registry().borrow();
            (r.elements().to_vec(), r.icons().to_vec())
        })
        .unwrap()
}

fn open_panel(
    cx: &mut TestAppContext,
    set: impl FnOnce(&mut vizdaw_app::DocumentModel),
) -> (
    scenes::Setup,
    gpui::WindowHandle<vizdaw_gpui::modify_panel::ModifyPanel>,
) {
    let mut s = scenes::document(cx, vizdaw_app::testing::editor_fake());
    s.update_model(|d| {
        d.open_modify(PanelTask::Change, None);
        set(d);
    });
    let doc = s.doc();
    s.cx.update(|_, cx| vizdaw_gpui::modify_panel::open_modify_panel(doc, cx));
    s.cx.run_until_parked();
    let panel = s
        .app
        .read_with(&s.cx, |a, _| a.modify_panel_of(doc).map(|w| w.handle))
        .and_then(|h| h.downcast::<vizdaw_gpui::modify_panel::ModifyPanel>())
        .expect("the panel");
    (s, panel)
}

fn panel_pictures(
    s: &scenes::Setup,
    panel: &gpui::WindowHandle<vizdaw_gpui::modify_panel::ModifyPanel>,
    menu: &str,
    titles: &[&str],
    pictures: &[AppIcon],
    chosen: &str,
) {
    panel_click(s, panel, "menu", menu);
    let (elements, icons) = panel_menu(s, panel);
    let rows = rows_icons(&elements, &icons);
    let want: Vec<(String, Option<AppIcon>)> = titles
        .iter()
        .zip(pictures)
        .map(|(t, p)| (t.to_string(), Some(*p)))
        .collect();
    let got: Vec<_> = rows.iter().map(|r| (r.0.clone(), r.1)).collect();
    assert_eq!(got, want, "{menu}");
    let selected: Vec<&str> = elements
        .iter()
        .filter(|e| e.role == "menuitem" && e.selected)
        .map(|e| &e.label[..])
        .collect();
    assert_eq!(selected, [chosen], "{menu}");
    // Close it again by choosing the one that is chosen.
    panel_click(s, panel, "menuitem", chosen);
}

#[gpui::test]
fn the_modify_panels_menus_show_their_pictures(cx: &mut TestAppContext) {
    // Change Values with a line amount: its Curve; with an oscillator,
    // its Wave.
    let (s, panel) = open_panel(cx, |d| d.set_modify_amount(AmountKind::Line));
    panel_pictures(
        &s,
        &panel,
        "Curve",
        &CurveKind::ALL.map(CurveKind::title),
        &CurveKind::ALL.map(AppIcon::of_curve),
        "Straight",
    );
    let (s, panel) = open_panel(cx, |d| d.set_modify_amount(AmountKind::Oscillator));
    panel_pictures(
        &s,
        &panel,
        "Wave",
        &WaveKind::ALL.map(WaveKind::title),
        &WaveKind::ALL.map(AppIcon::of_wave),
        "Sine",
    );
    // Strip Chart Line: Shape, then Curve (Curved), then Wave.
    let (s, panel) = open_panel(cx, |d| d.set_modify_kind(ModifyKind::Line));
    panel_pictures(
        &s,
        &panel,
        "Shape",
        &ShapeKind::ALL.map(ShapeKind::title),
        &ShapeKind::ALL.map(AppIcon::of_shape),
        "Straight",
    );
    let (s, panel) = open_panel(cx, |d| {
        d.set_modify_kind(ModifyKind::Line);
        d.set_modify_line_shape(ShapeKind::Curved);
    });
    panel_pictures(
        &s,
        &panel,
        "Curve",
        &LineCurve::ALL.map(LineCurve::title),
        &LineCurve::ALL.map(AppIcon::of_line_curve),
        "Ease Out",
    );
    let (s, panel) = open_panel(cx, |d| {
        d.set_modify_kind(ModifyKind::Line);
        d.set_modify_line_shape(ShapeKind::Oscillator);
    });
    panel_pictures(
        &s,
        &panel,
        "Wave",
        &WaveKind::ALL.map(WaveKind::title),
        &WaveKind::ALL.map(AppIcon::of_wave),
        "Sine",
    );
}

#[gpui::test]
fn the_ruler_and_list_menus_show_insert_icons(cx: &mut TestAppContext) {
    let mut s = scenes::arrangement(cx);
    right_click_ruler(&mut s);
    let rows = menu_icons(&mut s);
    let got: Vec<_> = rows.iter().map(|r| (&r.0[..], r.1)).collect();
    assert_eq!(
        got,
        [
            ("Insert Tempo Change", Some(AppIcon::TempoInsert)),
            ("Insert Meter Change", Some(AppIcon::MeterInsert)),
            // The tempo lane toggle (Task 12) has no picture.
            ("Show Tempo Lane", None)
        ]
    );
    let mut s = scenes::editor(cx, DetailEditorKind::List);
    s.click("button", "Insert Kind");
    let rows = menu_icons(&mut s);
    let held = |t: &str| {
        rows.iter()
            .find(|r| r.0 == t)
            .unwrap_or_else(|| panic!("{t}"))
            .1
    };
    assert_eq!(held("Tempo"), Some(AppIcon::TempoInsert));
    assert_eq!(held("Meter and Key"), Some(AppIcon::MeterInsert));
    assert_eq!(held("Note"), None);
}

/// A right press and release in the ruler, 120 points into the canvas.
fn right_click_ruler(s: &mut scenes::Setup) {
    let c = s.element("group", "Arrangement").bounds.origin;
    let at = point(c.x + px(120.), c.y + px(10.));
    s.cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    s.cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    s.cx.run_until_parked();
}

#[gpui::test]
fn the_add_track_menus_show_the_track_kinds(cx: &mut TestAppContext) {
    let kinds = [
        ("New Audio Track", Some(AppIcon::AudioTrack)),
        ("New Instrument Track", Some(AppIcon::InstrumentTrack)),
        ("New MIDI Track", Some(AppIcon::MidiTrack)),
    ];
    let mut s = scenes::arrangement(cx);
    s.click("button", "Add Track");
    let rows = menu_icons(&mut s);
    let got: Vec<_> = rows.iter().map(|r| (&r.0[..], r.1)).collect();
    assert_eq!(got, kinds, "the header row's menu");
    escape(&mut s);
    let mut s = scenes::mix(cx);
    s.click("button", "Add Track");
    let rows = menu_icons(&mut s);
    let got: Vec<_> = rows.iter().map(|r| (&r.0[..], r.1)).collect();
    assert_eq!(got, kinds, "the mixer bar's menu");
}

#[gpui::test]
fn a_disabled_menu_row_draws_a_disabled_icon(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, armed_fake());
    s.update_model(|d| d.toggle_record().unwrap());
    right_click_ruler(&mut s);
    let rows = menu_icons(&mut s);
    assert_eq!(rows.len(), 3, "{rows:?}");
    // The tempo lane toggle (Task 12) has no picture and stays enabled.
    let (inserts, toggle) = rows.split_at(2);
    assert_eq!(toggle[0].0, "Show Tempo Lane");
    assert!(toggle[0].1.is_none());
    for (title, icon, colour) in inserts {
        assert!(icon.is_some(), "{title}");
        assert_eq!(*colour, Hsla::from(rgb(colors::disabled())), "{title}");
    }
    escape(&mut s);
    s.update_model(|d| d.toggle_record().unwrap());
    right_click_ruler(&mut s);
    for (title, icon, colour) in menu_icons(&mut s).into_iter().take(2) {
        assert!(icon.is_some(), "{title}");
        assert_eq!(colour, Hsla::from(rgb(colors::text())), "{title}");
    }
}

/// The Operation menu's rows as the app drew them before menu rows could
/// hold a picture: each starts at x 342 and is 158 wide and 27.5 high.
/// The title is part of the row's text, so its left edge and the row's
/// width move together.
#[gpui::test]
fn a_menu_row_without_an_icon_is_as_before(cx: &mut TestAppContext) {
    let mut s = scenes::editor(cx, DetailEditorKind::StripChart);
    s.click("button", "Modify");
    s.click("menu", "Operation");
    let rows = menu_icons(&mut s);
    assert!(rows.len() > 1);
    assert!(rows.iter().all(|r| r.1.is_none()), "{rows:?}");
    for e in s.elements().into_iter().filter(|e| e.role == "menuitem") {
        assert_eq!(
            (e.bounds.left(), e.bounds.size),
            (px(342.), size(px(158.), px(27.5))),
            "{}",
            e.label
        );
    }
}

#[gpui::test]
fn the_pictures_start_at_one_x_whether_checked_or_not(cx: &mut TestAppContext) {
    let mut s = scenes::editor(cx, DetailEditorKind::StripChart);
    s.click("button", "Modify");
    s.click("menu", "Shape");
    let (elements, icons) = (s.elements(), s.icons());
    let items: Vec<_> = elements.iter().filter(|e| e.role == "menuitem").collect();
    assert!(items.iter().any(|e| e.selected) && items.iter().any(|e| !e.selected));
    let lefts: Vec<_> = items
        .iter()
        .map(|e| {
            scenes::icons_in(&icons, e.bounds)
                .into_iter()
                .rfind(|i| i.bounds.size == size(px(SIZE), px(SIZE)))
                .unwrap()
                .bounds
                .left()
                - e.bounds.left()
        })
        .collect();
    assert!(lefts.iter().all(|l| *l == lefts[0]), "{lefts:?}");
}
