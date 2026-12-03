//! The Mix view drawn for real: the first frame after switching to it
//! already holds the strips (the channel's `ui.screenshot` draws one frame
//! and captures it). Where the platform has an offscreen renderer (Metal
//! on macOS) the frame is rendered and its pixels checked: the master's
//! fader cap shows in its colour, its panel over the mixer's background,
//! Console's caps are shaded and its pan knob is knurled, with a yellow cap
//! and a round-ended pointer. Gradients are dithered, so those are
//! compared as lighter and darker, never exactly.

use std::sync::Arc;

use gpui::{AnyWindowHandle, App, HeadlessAppContext, WindowHandle};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, mixer_fake};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::strip_palette::tokens;
use vizdaw_gpui::{AppState, DocumentWindow};

fn app() -> (HeadlessAppContext, WindowHandle<DocumentWindow>) {
    let text = Arc::new(gpui::NoopTextSystem::new());
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(()), || {
        Ok(gpui_platform::current_headless_renderer().ok().flatten())
    });
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|| Ok(Arc::new(mixer_fake()))),
        Box::new(|_| Ok(Arc::new(mixer_fake()))),
    );
    let window = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        vizdaw_gpui::new_demo(cx).expect("a demo window")
    });
    cx.run_until_parked();
    (cx, window)
}

/// Switches to the Mix view in the theme `id`, then draws one whole frame as
/// `ui.screenshot` does, and answers what it captures and records, all in one update: no
/// effect runs between the switch and the frame (the real app draws on
/// its display's next refresh, the test platform at once).
fn switch_and_draw(
    id: &str,
    window: WindowHandle<DocumentWindow>,
    cx: &mut App,
) -> (Option<image::RgbaImage>, Vec<Element>) {
    let any: AnyWindowHandle = window.into();
    let (doc, registry) = window
        .read_with(cx, |v, _| (v.doc(), v.registry().clone()))
        .unwrap();
    any.update(cx, |_, w, cx| {
        AppState::global(cx).update(cx, |s, cx| {
            let mut prefs = vizdaw_app::Prefs::in_memory();
            prefs
                .set_raw("appearance", serde_json::json!({"theme": id}))
                .unwrap();
            s.set_prefs(prefs);
            s.store.with_document(doc, |d, _| {
                vizdaw_app::commands::perform_from_menu("ui.view_mix", d).expect("the Mix view")
            });
            cx.notify();
        });
        w.refresh();
        w.draw(cx).clear(cx);
        let shot = w.render_to_image().ok();
        let all = registry.borrow().elements().to_vec();
        (shot, all)
    })
    .unwrap()
}

#[test]
fn the_first_frame_of_the_mix_view_paints_its_strips() {
    let (mut cx, window) = app();
    let (shot, all) = cx.update(|cx| switch_and_draw("classic-light", window, cx));
    let fader = all
        .iter()
        .find(|e| e.role == "slider" && e.label == "Fader of Master")
        .unwrap_or_else(|| panic!("the first frame has no master fader: {all:#?}"))
        .bounds;
    let Some(image) = shot else {
        // No offscreen renderer here: the frame's records must do.
        return;
    };
    let scale = image.width() as f32 / 1440.;
    let px = |x: f32, y: f32| image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
    let t = tokens();
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255];
    // Down the middle of the cap column: the cap is somewhere there.
    let x = f32::from(fader.origin.x) + 24. + 18.;
    let top = f32::from(fader.origin.y);
    let h = f32::from(fader.size.height);
    let cap = rgb(t.strip_master);
    let seen: Vec<[u8; 4]> = (0..h as i32).map(|dy| px(x, top + dy as f32)).collect();
    assert!(
        seen.contains(&cap),
        "the master's cap is not painted in its fader: {:?}",
        &seen[..seen.len().min(8)]
    );
    // The strip's panel shows over the mixer's background.
    let panel = px(f32::from(fader.origin.x) - 4., top - 4.);
    assert_eq!(panel, rgb(t.surface_raised), "the master's panel");
}

#[test]
fn consoles_caps_are_shaded() {
    let (mut cx, window) = app();
    let (shot, all) = cx.update(|cx| switch_and_draw("console", window, cx));
    let fader = all
        .iter()
        .find(|e| e.role == "slider" && e.label == "Fader of Master")
        .expect("the master's fader")
        .bounds;
    let Some(image) = shot else {
        return;
    };
    let t = tokens();
    // The cap's body, where the scene has it.
    let any: AnyWindowHandle = window.into();
    let (cap, scale) = cx
        .update(|cx| {
            any.update(cx, |_, w, _| {
                let colour = gpui::Background::from(gpui::rgb(t.strip_master));
                let inside = fader.scale(w.scale_factor());
                let cap = w
                    .painted_quads()
                    .into_iter()
                    .find(|q| q.background == colour && inside.contains(&q.bounds.center()))
                    .expect("the master's cap");
                (cap.bounds, w.scale_factor())
            })
        })
        .unwrap();
    let (left, top) = (cap.left().0 / scale, cap.top().0 / scale);
    let (mid, bottom) = (left + 14.5, cap.bottom().0 / scale);
    // How light a point is: its three channels' sum.
    let shot_scale = image.width() as f32 / 1440.;
    let light = |x: f32, y: f32| -> i32 {
        let p = image.get_pixel((x * shot_scale) as u32, (y * shot_scale) as u32);
        p.0[..3].iter().map(|c| i32::from(*c)).sum()
    };
    let colour: i32 = [16, 8, 0]
        .iter()
        .map(|s| ((t.strip_master >> s) & 0xff) as i32)
        .sum();
    // The four points above the first ridge and the three below the last.
    for dy in [1.25, 2.25, 3.25] {
        let got = light(mid, top + dy);
        assert!(got > colour + 30, "{dy} from the top: {got}, not {colour}");
    }
    for dy in [0.75, 1.75, 2.75] {
        let got = light(mid, bottom - dy);
        assert!(got < colour - 60, "{dy} from the end: {got}, not {colour}");
    }
    // Right under the cap, beside the well and its ticks, lies the shadow;
    // past the cap's side at the same height is the bare strip.
    let (under, bare) = (
        light(mid + 11., bottom + 0.25),
        light(mid + 16.5, bottom + 0.25),
    );
    assert!(under < bare - 30, "under the cap {under}, beside it {bare}");
    // A ridge is darker than the cap above and its light edge below it.
    let middle = (top + bottom) / 2.;
    let (above, ridge, edge) = (
        light(mid + 8., middle + 2.5),
        light(mid + 8., middle + 3.75),
        light(mid + 8., middle + 4.75),
    );
    assert!(
        ridge < above - 60 && ridge < edge - 60,
        "above {above}, the ridge {ridge}, its edge {edge}"
    );
}

/// Master's neighbour, Bus 1, has the pan knob: centred, so it points up.
#[test]
fn consoles_pan_cap_is_yellow() {
    let (mut cx, window) = app();
    let (shot, all) = cx.update(|cx| switch_and_draw("console", window, cx));
    let knob = all
        .iter()
        .find(|e| e.role == "slider" && e.label == "Pan knob of Bus 1")
        .expect("the bus's pan knob")
        .bounds;
    let Some(image) = shot else {
        return;
    };
    let scale = image.width() as f32 / 1440.;
    let (mx, my) = (f32::from(knob.center().x), f32::from(knob.center().y));
    // The colour `x` right of the knob's centre and `y` below it.
    let at = |x: f32, y: f32| -> [i32; 3] {
        let p = image.get_pixel(((mx + x) * scale) as u32, ((my + y) * scale) as u32);
        [p.0[0], p.0[1], p.0[2]].map(i32::from)
    };
    let t = tokens();
    // The cap, off the pointer: the pan colour's hue, whatever the light
    // on it.
    let hue = |c: u32| gpui::Hsla::from(gpui::rgb(c)).h;
    for (x, y) in [(-7., 0.), (7., 0.), (0., 7.), (-5., -5.), (5., 5.)] {
        let [r, g, b] = at(x, y);
        let c = ((r << 16) | (g << 8) | b) as u32;
        assert!(r - b > 60, "the cap at {x}, {y} is grey: {c:06x}");
        assert!(
            (hue(c) - hue(t.control_pan)).abs() < 0.03,
            "the cap at {x}, {y} is {c:06x}, not {:06x}'s hue",
            t.control_pan
        );
    }
    // The pointer reaches 0.46 of the cap (10.80) with its round end: a
    // butt end would stop 1.33 short of it.
    let far = |c: [i32; 3]| -> i32 {
        let want = [16, 8, 0].map(|s| ((t.knob_indicator >> s) & 0xff) as i32);
        c.iter().zip(want).map(|(a, b)| (a - b).abs()).sum()
    };
    let (body, end, cap) = (at(0., -6.), at(0., -9.9), at(3.5, -9.9));
    assert!(far(body) < 30, "the pointer's body is {body:?}");
    assert!(
        far(end) < far(cap) / 2,
        "its end is {end:?}, the cap {cap:?}"
    );
    // The skirt's teeth: the light ones lighter than the dark ones, taken
    // all round (a tooth is thinner than a pixel is wide at 1x).
    let skirt: f32 = 19. - 0.65;
    let ring = |odd: u32| -> i32 {
        (0..24)
            .map(|i| {
                let a = ((2 * i + odd) as f32 * 7.5).to_radians();
                at(skirt * a.cos(), -skirt * a.sin()).iter().sum::<i32>()
            })
            .sum::<i32>()
            / 24
    };
    let (light, dark) = (ring(0), ring(1));
    assert!(light > dark + 60, "light teeth {light}, dark ones {dark}");
}

/// Console's bands, the strip's full width: beside the pan knob, in the
/// strip's side padding, the dark band; beside the sends' menu the light
/// one; master, with no sends, has the panel there. The bands are solid,
/// so their colours are exact; the panel is a gradient.
#[test]
fn consoles_strip_has_bands() {
    let (mut cx, window) = app();
    let (shot, all) = cx.update(|cx| switch_and_draw("console", window, cx));
    let find = |role: &str, label: &str| {
        all.iter()
            .find(|e| e.role == role && e.label == label)
            .unwrap_or_else(|| panic!("no {role} {label:?}"))
            .bounds
    };
    let pan = find("slider", "Pan knob of Bus 1");
    let sends = find("menu", &vizdaw_app::mixer::SendLabels::add_menu("Bus 1"));
    let master = find("slider", "Fader of Master");
    let Some(image) = shot else {
        return;
    };
    let t = vizdaw_app::theme::theme("console").unwrap();
    let scale = image.width() as f32 / 1440.;
    let px = |x: f32, y: f32| image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255];
    let (dark, light) = (rgb(t.band.dark.rgb), rgb(t.band.light.rgb));
    // 3 points in from the strip's edge, in its 6-point side padding.
    let side = vizdaw_app::mixer::layout::StripLayout::SIDE_PADDING as f32;
    let pad = |b: gpui::Bounds<gpui::Pixels>| f32::from(b.origin.x) - side + 3.;
    assert_eq!(
        px(pad(pan), f32::from(pan.center().y)),
        dark,
        "beside the pan"
    );
    assert_eq!(
        px(pad(sends), f32::from(sends.center().y)),
        light,
        "beside the sends"
    );
    // Master's column at the sends' height: no band.
    let master_x = f32::from(master.origin.x) + 3.;
    let there = px(master_x, f32::from(sends.center().y));
    assert!(
        there != light && there != dark,
        "master's panel at the sends: {there:?}"
    );
    // The panel's gradient runs from its lighter top to its darker
    // bottom: beside master's name and under its mode menu, in the side
    // padding (dithered, so compared with a margin).
    let light_of = |p: [u8; 4]| -> i32 { p[..3].iter().map(|c| i32::from(*c)).sum() };
    let (name, mode) = (find("text", "Master"), find("menu", "Automation of Master"));
    let x = pad(mode);
    let (top, bottom) = (
        light_of(px(x, f32::from(name.center().y))),
        light_of(px(x, f32::from(mode.bottom()) + 5.)),
    );
    assert!(
        top > bottom + 20,
        "the panel's top {top}, its bottom {bottom}"
    );
}
