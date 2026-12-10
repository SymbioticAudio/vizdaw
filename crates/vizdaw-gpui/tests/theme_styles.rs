//! The themes' drawing styles (slice 10t): a hairline is drawn at the alpha
//! its token carries, legends take the theme's type, a fader's cap its
//! style, a knob its skirt, and a number box is a readout. Where the test
//! platform renders nothing, the layers are read and the scene's quads
//! counted.

mod mixer_support;

use std::path::Path;
use std::sync::Arc;

use gpui::{Background, Bounds, Hsla, TestAppContext, point, px, rgb, size};
use serde_json::json;
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::FakeCore;
use vizdaw_app::theme::{CapStyle, KnobFinish, KnobSkirt, PanelBands, Theme, theme};
use vizdaw_gpui::AppState;
use vizdaw_gpui::appearance::contrast;
use vizdaw_gpui::arrangement::colors;
use vizdaw_gpui::controls::KnobSize;
use vizdaw_gpui::controls::fader::{self, CapLook};
use vizdaw_gpui::controls::knob::{face, indicator, knurls};
use vizdaw_gpui::controls::number_box::edge;
use vizdaw_gpui::controls::relief::{Layer, down, shade};
use vizdaw_gpui::drum_grid::empty_cell_fill;
use vizdaw_gpui::legend::family;
use vizdaw_gpui::mixer_view::{SOLO_DIMMED, panel_fill};
use vizdaw_gpui::plugin_windows::window_colours;
use vizdaw_gpui::sheet_host::card_colours;
use vizdaw_gpui::strip_chart::centre_line;
use vizdaw_gpui::strip_palette::tokens;
use vizdaw_gpui::transport_bar;

const IDS: [&str; 6] = [
    "classic-light",
    "studio-dark",
    "flat",
    "console",
    "symbiotic",
    "eg13",
];

fn use_prefs(cx: &mut TestAppContext, prefs_json: serde_json::Value) {
    cx.update(|cx| {
        let state = AppState::global(cx);
        state.update(cx, |s, _| {
            let mut prefs = vizdaw_app::Prefs::in_memory();
            prefs.set_raw("appearance", prefs_json).unwrap();
            s.set_prefs(prefs);
        });
    });
}

fn use_theme(cx: &mut TestAppContext, id: &str) -> &'static Theme {
    use_prefs(cx, json!({"theme": id}));
    theme(id).unwrap()
}

fn app(cx: &mut TestAppContext) {
    let store = DocumentStore::with_core(Arc::new(FakeCore::new()));
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
    });
}

#[gpui::test]
fn a_hairline_keeps_its_alpha(cx: &mut TestAppContext) {
    app(cx);
    for (id, want) in [
        ("studio-dark", 0xFFFFFF1F),
        ("console", 0x000000B3),
        ("eg13", 0x00000033),
        ("classic-light", 0x7A7A7AFF),
        ("flat", 0xD4D4D4FF),
        ("symbiotic", 0x000000FF),
    ] {
        let t = use_theme(cx, id);
        assert_eq!(tokens().separator, gpui::rgba(want), "{id}");
        let drawn = Hsla::from(tokens().separator);
        let sep = colors::paint(t.surface.separator);
        for (a, b, what) in [
            (drawn.h, sep.h, "h"),
            (drawn.s, sep.s, "s"),
            (drawn.l, sep.l, "l"),
            (drawn.a, sep.a, "a"),
        ] {
            assert!((a - b).abs() < 1e-4, "{id}: {what} drawn {a} against {b}");
        }
        assert_eq!(colors::separator(), sep, "{id}");
        assert_eq!(transport_bar::colors::border(), sep, "{id}");
        assert_eq!(card_colours().border, sep, "{id}");
        assert_eq!(window_colours().divider, sep, "{id}");
        assert_eq!(window_colours().track, sep, "{id}");
        assert_eq!(
            sep.a,
            f32::from(t.surface.separator.alpha) / 255.,
            "{id}: the alpha is the token's"
        );
    }
}

/// Code that sets its own alpha on the hairline colour replaces the token's
/// (Swift's `withAlphaComponent`); it does not multiply it.
#[gpui::test]
fn a_hairline_given_its_own_alpha_replaces_the_tokens(cx: &mut TestAppContext) {
    app(cx);
    for id in IDS {
        use_theme(cx, id);
        let sep: Hsla = colors::separator();
        assert_eq!(empty_cell_fill().a, 0.15, "{id}: an empty drum cell");
        assert_eq!(centre_line().a, 0.6, "{id}: the strip chart's centre line");
        assert_eq!(
            (empty_cell_fill().h, empty_cell_fill().l),
            (sep.h, sep.l),
            "{id}"
        );
        assert_eq!((centre_line().h, centre_line().l), (sep.h, sep.l), "{id}");
    }
}

/// Nothing under `src` reads the separator's channels without its alpha.
#[test]
fn no_file_drops_the_separators_alpha() {
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut bad = vec![];
    for f in files {
        for (n, line) in std::fs::read_to_string(&f).unwrap().lines().enumerate() {
            let code = line.split("//").next().unwrap();
            if (code.contains("separator.rgb") && !code.contains("separator.rgba()"))
                || code.contains("surface_separator")
                || (code.contains("rgb(") && code.contains(".separator"))
            {
                bad.push(format!("{}:{}", f.display(), n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn a_missing_family_is_never_set() {
    use vizdaw_gpui::fonts;
    let t = |id| theme(id).unwrap();
    // The platform's first faces (the Mac's on macOS), and its last
    // fallbacks (Barlow and Nimbus Sans Narrow on Linux).
    let (tech, cond) = (fonts::TECHNICAL, fonts::CONDENSED);
    let first = |f: &str| f == tech[0] || f == cond[0];
    assert_eq!(family(t("console"), &first), Some(tech[0]));
    assert_eq!(family(t("eg13"), &first), Some(cond[0]));
    assert_eq!(family(t("symbiotic"), &first), Some(cond[0]));
    let (tech_last, cond_last) = (tech[tech.len() - 1], cond[cond.len() - 1]);
    assert_eq!(family(t("console"), &|f| f == tech_last), Some(tech_last));
    assert_eq!(family(t("eg13"), &|f| f == cond_last), Some(cond_last));
    for id in IDS {
        assert_eq!(family(t(id), &|_| false), None, "{id}");
    }
    for id in ["classic-light", "studio-dark", "flat"] {
        assert_eq!(family(t(id), &|_| true), None, "{id}");
    }
}

#[gpui::test]
fn the_font_follows_the_theme_data(cx: &mut TestAppContext) {
    use gpui::Styled as _;
    use vizdaw_gpui::fonts;
    use vizdaw_gpui::legend::{Typed, current_family, set_installed};
    app(cx);
    set_installed(&[fonts::TECHNICAL[0]]);
    for (id, want) in [
        ("classic-light", None),
        ("console", Some(fonts::TECHNICAL[0])),
        ("symbiotic", None),
    ] {
        use_theme(cx, id);
        assert_eq!(current_family(), want, "{id}");
        let mut style = gpui::div().legend_type(theme(id).unwrap().type_scale.label, None);
        let got = style.style().text.font_family.as_ref().map(|f| f.as_ref());
        assert_eq!(got, want, "{id}: the family set on the element");
    }
    // A new installed set drops the kept answers.
    set_installed(&[fonts::CONDENSED[0]]);
    use_theme(cx, "symbiotic");
    assert_eq!(current_family(), Some(fonts::CONDENSED[0]));
    set_installed(&[]);
    assert_eq!(
        current_family(),
        None,
        "set_installed clears the kept answer"
    );
    use_theme(cx, "console");
    assert_eq!(current_family(), None);
}

#[test]
fn a_type_is_its_size_and_weight() {
    use gpui::{FontWeight, Styled, px};
    use vizdaw_app::theme::{TypeStyle, TypeWeight};
    use vizdaw_gpui::legend::{Typed, digits_features};
    let all = [
        (TypeWeight::UltraLight, FontWeight::EXTRA_LIGHT),
        (TypeWeight::Thin, FontWeight::THIN),
        (TypeWeight::Light, FontWeight::LIGHT),
        (TypeWeight::Regular, FontWeight::NORMAL),
        (TypeWeight::Medium, FontWeight::MEDIUM),
        (TypeWeight::Semibold, FontWeight::SEMIBOLD),
        (TypeWeight::Bold, FontWeight::BOLD),
        (TypeWeight::Heavy, FontWeight::EXTRA_BOLD),
        (TypeWeight::Black, FontWeight::BLACK),
    ];
    for (w, want) in all {
        let mut d = gpui::div().type_size(TypeStyle {
            size: 13.,
            weight: w,
        });
        assert_eq!(d.style().text.font_weight, Some(want), "{w:?}");
        assert_eq!(d.style().text.font_size, Some(px(13.).into()));
    }
    let mut d = gpui::div().legend_type(
        TypeStyle {
            size: 11.,
            weight: TypeWeight::Medium,
        },
        Some(FontWeight::BOLD),
    );
    assert_eq!(d.style().text.font_weight, Some(FontWeight::BOLD));
    let mut d = gpui::div().digits();
    assert_eq!(d.style().text.font_features, Some(digits_features()));
    assert_eq!(
        digits_features().tag_value_list(),
        [("tnum".to_string(), 1)]
    );
}

fn marks9() -> Vec<f64> {
    fader::marks().into_iter().map(|m| m.0).collect()
}

/// A bus fader's layers in theme `t`, half way up 200 points.
fn cap_layers(t: &Theme, scale: f32) -> Vec<Layer> {
    let look = CapLook {
        value: 0.5,
        throw: 200.,
        cap: rgb(t.strip.bus.rgb),
        scale,
    };
    fader::layers(&look, &marks9(), t)
}

#[test]
fn consoles_cap_is_ridged_and_shaded() {
    let t = theme("console").unwrap();
    let l = cap_layers(t, 2.);
    assert_eq!(l.len(), 1 + 18 + 1 + 1 + 1 + 16 + 1);
    let (shadow, body, shine) = (l[19], l[20], l[21]);
    assert_eq!(shadow.bounds.origin.x, body.bounds.origin.x);
    assert_eq!(shadow.bounds.origin.y - body.bounds.origin.y, px(1.5));
    assert_eq!(shadow.bounds.size, body.bounds.size);
    assert_eq!(
        shadow.fill,
        Background::from(colors::paint(t.relief.shadow))
    );
    assert_eq!(body.fill, Background::from(rgb(t.strip.bus.rgb)));
    assert_eq!(body.border, None);
    assert_eq!(body.bounds.size, size(px(29.), px(42.)));
    assert_eq!(body.bounds.center(), point(px(18.), px(121.)));
    assert_eq!(shine.bounds, body.bounds);
    assert_eq!(shine.fill, down(t.relief.cap_top, t.relief.cap_bottom));
    for x in [shadow, body, shine] {
        assert_eq!(x.radius, t.radius.s);
    }
    assert_eq!(
        l[38].fill,
        Background::from(colors::paint(t.fader.cap_line))
    );
    assert_eq!(l[38].bounds.center(), body.bounds.center());
    assert_eq!(l[38].bounds.size, size(px(25.), px(2.)));
}

/// Four ridges above the value line and four below, each with its light
/// edge right under it, at the cap's elevenths and on whole device pixels.
#[test]
fn the_ridges_are_symmetrical_about_the_value_line() {
    let t = theme("console").unwrap();
    for scale in [1., 1.5, 2., 3.] {
        let l = cap_layers(t, scale);
        let device = |p: gpui::Pixels| f32::from(p) * scale;
        let whole = |v: f32| (v - v.round()).abs() < 1e-3;
        let middle = device(l[38].bounds.center().y);
        let pitch = 42. / 11. * scale;
        let (dark, light) = (
            Background::from(colors::paint(t.relief.shadow)),
            Background::from(colors::paint(t.relief.highlight)),
        );
        for (i, pair) in l[22..38].chunks(4).enumerate() {
            let [up, up_edge, low, low_edge] = pair else {
                panic!("{scale}: a ridge has four layers")
            };
            let what = format!("{scale}x, ridge {}", i + 1);
            assert_eq!((up.fill, low.fill), (dark, dark), "{what}");
            assert_eq!((up_edge.fill, low_edge.fill), (light, light), "{what}");
            for (line, edge) in [(up, up_edge), (low, low_edge)] {
                assert_eq!(line.bounds.left(), px(7.5), "{what}");
                assert_eq!(line.bounds.size.width, px(21.), "{what}");
                assert_eq!(edge.bounds.left(), px(7.5), "{what}");
                assert_eq!(edge.bounds.size.width, px(21.), "{what}");
                let gap = device(edge.bounds.top()) - device(line.bounds.bottom());
                assert!(gap.abs() < 1e-3, "{what}: {gap} between it and its edge");
                for y in [
                    line.bounds.top(),
                    line.bounds.bottom(),
                    edge.bounds.bottom(),
                ] {
                    assert!(whole(device(y)), "{what}: {y:?} is between pixels");
                }
                assert!(edge.bounds.size.height > px(0.), "{what}");
            }
            let off = |x: &Layer| device(x.bounds.center().y) - middle;
            assert!((off(up) + off(low)).abs() < 1e-3, "{what}: lopsided");
            assert!(
                (off(low) - (i + 1) as f32 * pitch).abs() <= 1.,
                "{what}: {} from the middle",
                off(low)
            );
        }
    }
}

#[test]
fn the_other_caps_are_flat() {
    for id in IDS.into_iter().filter(|id| *id != "console") {
        let t = theme(id).unwrap();
        let l = cap_layers(t, 2.);
        assert_eq!(l.len(), 1 + 18 + 1 + 1, "{id}");
        let outline = (id != "flat").then(|| (1., colors::paint(t.fader.cap_line).opacity(0.6)));
        assert_eq!(l[19].border, outline, "{id}");
        assert_eq!(l[19].fill, Background::from(rgb(t.strip.bus.rgb)), "{id}");
        assert_eq!(l[19].bounds.size, size(px(29.), px(42.)), "{id}");
        assert_eq!(
            l.iter().filter(|x| x.border.is_some()).count(),
            usize::from(id != "flat"),
            "{id}: only the cap has a border"
        );
    }
}

/// No built-in theme is ridged without a relief; one that is gets the ridges
/// alone, in the value line's colour.
#[test]
fn ridges_without_a_relief_are_plain_lines() {
    let mut t = theme("classic-light").unwrap().clone();
    t.styles.cap_style = CapStyle::Ridged;
    let l = cap_layers(&t, 2.);
    assert_eq!(l.len(), 1 + 18 + 1 + 8 + 1);
    assert_eq!(l[19].border, None);
    let line = Background::from(colors::paint(t.fader.cap_line).opacity(0.4));
    assert!(l[20..28].iter().all(|x| x.fill == line));
}

/// A flush cap casts no shadow, even in a theme with a relief.
#[test]
fn a_flush_cap_casts_no_shadow() {
    let mut t = theme("console").unwrap().clone();
    t.styles.cap_style = CapStyle::Flush;
    let l = cap_layers(&t, 2.);
    assert_eq!(l.len(), 1 + 18 + 1 + 1 + 1);
    assert_eq!(l[19].fill, Background::from(rgb(t.strip.bus.rgb)));
    assert_eq!(l[20].fill, down(t.relief.cap_top, t.relief.cap_bottom));
}

#[test]
fn a_shade_runs_from_the_highlight_to_the_shadow() {
    let t = theme("console").unwrap();
    let b = Bounds::new(point(px(1.), px(2.)), size(px(30.), px(30.)));
    let [top, bottom] = shade(b, 15., t);
    let (hi, lo) = (
        colors::paint(t.relief.highlight),
        colors::paint(t.relief.shadow),
    );
    let stop = gpui::linear_color_stop;
    assert_eq!(
        top.fill,
        gpui::linear_gradient(180., stop(hi, 0.), stop(hi.alpha(0.), 0.5))
    );
    assert_eq!(
        bottom.fill,
        gpui::linear_gradient(180., stop(lo.alpha(0.), 0.5), stop(lo, 1.))
    );
    for l in [top, bottom] {
        assert_eq!((l.bounds, l.radius, l.border), (b, 15., None));
    }
}

/// The quads GPUI paints for the control `label` (it splits a rounded or
/// bordered layer into up to five).
fn quads_of(s: &mut mixer_support::Setup, role: &str, label: &str) -> Vec<gpui::Quad> {
    let b = s.element(role, label).bounds;
    s.cx.update(|w, _| {
        // Two points around, for a shadow or ring that reaches over.
        let b = b.dilate(px(2.)).scale(w.scale_factor());
        w.painted_quads()
            .into_iter()
            .filter(|q| b.intersect(&q.bounds) == q.bounds)
            .collect()
    })
}

/// Theme `id`, with the window drawn in it.
fn drawn_in(s: &mut mixer_support::Setup, id: &str) -> &'static Theme {
    let t = use_theme(&mut s.cx, id);
    s.cx.update(|w, _| w.refresh());
    s.cx.run_until_parked();
    t
}

/// The limits are the numbers measured when the caps got their styles.
/// Before: 29 in every theme but the square ones (Flat, Symbiotic: 25).
#[gpui::test]
fn a_fader_keeps_to_its_budget(cx: &mut TestAppContext) {
    let mut s = mixer_support::setup(cx, vizdaw_app::testing::mixer_fake());
    for (id, most) in [
        ("classic-light", 29),
        ("studio-dark", 29),
        ("flat", 21),
        ("console", 55),
        ("symbiotic", 25),
        ("eg13", 29),
    ] {
        let t = drawn_in(&mut s, id);
        let labels = s.fader_labels();
        assert_eq!(labels.len(), 3, "{labels:?}");
        for label in labels {
            let painted = quads_of(&mut s, "slider", &label);
            assert!(
                painted.len() <= most,
                "{id}, {label}: {} quads, at most {most}",
                painted.len()
            );
            // What is painted is the list: each of its fills is there.
            let look = cap_layers(t, 2.);
            assert!(painted.len() >= look.len(), "{id}, {label}");
            let cap = rgb(t.strip.bus.rgb).into();
            for l in look.iter().filter(|l| l.fill != cap) {
                assert!(
                    painted.iter().any(|q| q.background == l.fill),
                    "{id}, {label}: nothing is painted in {:?}",
                    l.fill
                );
            }
        }
    }
}

const SIZES: [KnobSize; 3] = [KnobSize::Small, KnobSize::Medium, KnobSize::Large];

/// A disc `across` points wide about the knob's centre.
fn is_disc(l: &Layer, across: f64) -> bool {
    let r = px((across / 2.) as f32);
    let half = |p: gpui::Pixels, want: gpui::Pixels| (p - want).abs() < px(1e-3);
    half(l.bounds.left(), -r)
        && half(l.bounds.top(), -r)
        && half(l.bounds.right(), r)
        && half(l.bounds.bottom(), r)
        && px(l.radius) == r
}

#[test]
fn console_knobs_are_knurled_with_a_coloured_cap() {
    let t = theme("console").unwrap();
    let yellow = rgb(t.control.pan.rgb);
    for size in [KnobSize::Small, KnobSize::Medium] {
        let f = face(size, yellow, t);
        assert!(!f.arc && f.knurled, "{size:?}");
        let d = size.diameter();
        assert_eq!(f.skirt.len(), 3, "{size:?}");
        assert!(f.skirt.iter().all(|l| is_disc(l, d)), "{size:?}");
        assert_eq!(
            f.skirt[0].fill,
            Background::from(colors::paint(t.knob.skirt))
        );
        assert_eq!(
            f.skirt[1..],
            shade(f.skirt[0].bounds, f.skirt[0].radius, t)[..]
        );
        assert_eq!(f.cap.len(), 2, "{size:?}");
        assert!(
            f.cap.iter().all(|l| is_disc(l, d * size.cap_ratio())),
            "{size:?}"
        );
        assert_eq!(f.cap[0].fill, Background::from(yellow));
        assert_eq!(f.cap[0].border, None);
        assert_eq!(f.cap[1].fill, down(t.relief.cap_top, t.relief.cap_bottom));
        assert_eq!(
            f.cap[1].border,
            Some((0.75, colors::paint(t.relief.shadow)))
        );
    }
}

#[test]
fn the_other_knobs_keep_their_arc() {
    for id in IDS.into_iter().filter(|id| *id != "console") {
        let t = theme(id).unwrap();
        for size in SIZES {
            let f = face(size, rgb(t.control.pan.rgb), t);
            assert!(f.arc && !f.knurled, "{id}, {size:?}");
            assert_eq!((f.skirt.len(), f.cap.len()), (1, 1), "{id}, {size:?}");
            let fill = |c| Background::from(colors::paint(c));
            assert_eq!(f.skirt[0].fill, fill(t.knob.skirt), "{id}");
            assert_eq!(f.cap[0].fill, fill(t.knob.cap), "{id}");
            assert_eq!((f.skirt[0].border, f.cap[0].border), (None, None), "{id}");
        }
    }
}

/// No built-in theme has these: a knurled skirt shows the value by its
/// pointer on a coloured cap even where nothing is shaded, and the relief
/// is for the shaded finish only (Swift).
#[test]
fn a_flat_knurled_knob_has_no_teeth_and_no_shade() {
    let mut no_relief = theme("classic-light").unwrap().clone();
    no_relief.styles.knob_skirt = KnobSkirt::Knurled;
    no_relief.knob_finish = KnobFinish::Shaded;
    let mut flat = theme("console").unwrap().clone();
    flat.knob_finish = KnobFinish::Flat;
    for t in [no_relief, flat] {
        let pan = rgb(t.control.pan.rgb);
        let f = face(KnobSize::Medium, pan, &t);
        assert!(!f.arc && !f.knurled, "{}", t.id);
        assert_eq!((f.skirt.len(), f.cap.len()), (1, 1), "{}", t.id);
        assert_eq!(f.cap[0].fill, Background::from(pan), "{}", t.id);
        assert_eq!(f.cap[0].border, None, "{}", t.id);
    }
}

/// The mixer with a send on Synth, for a small knob.
fn with_a_send() -> vizdaw_app::testing::FakeSession {
    let f = vizdaw_app::testing::mixer_fake();
    f.edit_mixer(|m| {
        m.strips[0].sends = vec![vizdaw_ffi::mixer::SendRow {
            target: 2,
            level_db: -6.0,
            pre_fader: false,
            enabled: true,
        }];
    });
    f
}

/// At most 5 layers and 25 quads, in Console alone. In every theme it was
/// 10 quads before the skirts got their style, and is in the others.
#[gpui::test]
fn a_knob_keeps_to_its_budget(cx: &mut TestAppContext) {
    let mut s = mixer_support::setup(cx, with_a_send());
    for id in IDS {
        let t = drawn_in(&mut s, id);
        let most = if id == "console" { 25 } else { 10 };
        for (label, size, function) in [
            ("Send knob 1 of Synth", KnobSize::Small, t.control.send),
            ("Pan knob of Synth", KnobSize::Medium, t.control.pan),
        ] {
            let f = face(size, rgb(function.rgb), t);
            let layers = [f.skirt, f.cap].concat();
            assert!(layers.len() <= 5, "{id}, {label}: {} layers", layers.len());
            let painted = quads_of(&mut s, "slider", label);
            assert!(
                painted.len() <= most,
                "{id}, {label}: {} quads, at most {most}",
                painted.len()
            );
            // What is painted is the list, all about one centre.
            for l in &layers {
                assert!(
                    painted.iter().any(|q| q.background == l.fill),
                    "{id}, {label}: nothing is painted in {:?}",
                    l.fill
                );
            }
            let centre = painted[0].bounds.center();
            assert!(
                painted.iter().all(|q| q.bounds.center() == centre),
                "{id}, {label}: the cap is off the skirt's centre"
            );
        }
    }
}

/// The teeth, rasterised as the atlas does: 24 light and 24 dark in turn
/// round the skirt's edge, nothing further in, and never one on the other.
#[gpui::test]
fn the_knurls_draw(cx: &mut TestAppContext) {
    let renderer = cx.update(|cx| cx.svg_renderer());
    let mut keys = std::collections::HashSet::new();
    for size in SIZES {
        let d = size.diameter();
        let masks = knurls(size).each_ref().map(|(key, svg)| {
            assert!(keys.insert(key.clone()), "{key} names two pictures");
            let svg = renderer.parse_svg(svg).expect("an SVG");
            renderer.render_parsed(&svg, 2.).expect("a picture")
        });
        let side = masks[0].size(0).width.0 as usize;
        let scale = side as f64 / d;
        assert!(scale >= 2., "{size:?}: {scale} pixels to a point");
        let ink = |mask: usize, x: usize, y: usize| {
            masks[mask].as_bytes(0).unwrap()[(y * side + x) * 4 + 3] > 0
        };
        for y in 0..side {
            for x in 0..side {
                let (light, dark) = (ink(0, x, y), ink(1, x, y));
                assert!(!(light && dark), "{size:?}: both at {x}, {y}");
                let off = |p: usize| (p as f64 + 0.5) / scale - d / 2.;
                let r = off(x).hypot(off(y));
                assert!(
                    !(light || dark) || r >= 0.8 * d / 2.,
                    "{size:?}: ink {r} from the centre"
                );
            }
        }
        // In the middle of each tooth's length there is ink of its own mask.
        let band = (d - d * size.cap_ratio()) / 2.;
        let r = d / 2. - (0.15 * band + 0.25) / 2.;
        for i in 0..48 {
            let a = (f64::from(i) * 7.5).to_radians();
            let at = |v: f64| ((d / 2. + v) * scale) as usize;
            let (x, y) = (at(r * a.cos()), at(-r * a.sin()));
            let got = (ink(0, x, y), ink(1, x, y));
            assert_eq!(got, (i % 2 == 0, i % 2 == 1), "{size:?}, tooth {i}");
        }
        assert!(std::ptr::eq(knurls(size), knurls(size)), "built once");
    }
}

#[test]
fn the_indicator_is_a_capsule() {
    let cap = 38. * KnobSize::Medium.cap_ratio();
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a}, not {b}");
    let (from, to, width) = indicator(KnobSize::Medium, 0.5);
    close(width, 0.07 * 38.);
    close(from.x, 0.);
    close(to.x, 0.);
    assert!(to.y < from.y && from.y < 0., "it points straight up");
    close(from.y - to.y + width, 0.42 * cap);
    close((from.y + to.y) / 2., -0.25 * cap);
    // At the sweep's start it points down to the left; a small knob's is
    // two points wide.
    let (from, to, width) = indicator(KnobSize::Small, 0.);
    assert!(to.x < from.x && to.y > from.y);
    close(to.x, -to.y);
    close(width, 2.);
}

/// The readout's edge, its lit fill and digits, closed and while typing.
#[gpui::test]
fn a_number_box_is_a_readout(cx: &mut TestAppContext) {
    const BOX: (&str, &str) = ("textfield", "Pan of Synth");
    let mut s = mixer_support::setup(cx, vizdaw_app::testing::mixer_fake());
    for id in IDS {
        let t = drawn_in(&mut s, id);
        let text = colors::paint(t.readout.text);
        let lit = Background::from(colors::paint(t.readout.background));
        assert_eq!(edge(false, false), (text.opacity(0.35), 1.), "{id}");
        let error = (colors::paint(t.state.error), 1.);
        assert_eq!(edge(true, false), error, "{id}");
        assert_eq!(edge(true, true), error, "{id}");
        let focus = (colors::paint(t.surface.focus_ring), 2.);
        assert_eq!(edge(false, true), focus, "{id}");
        // A square box's edge is four plain strips of its colour.
        let edged = |q: &gpui::Quad, c: Hsla| {
            (q.border_color == c && q.border_widths.top.0 > 0.) || q.background == c.into()
        };
        let resting = |q: &gpui::Quad| edged(q, text.opacity(0.35));
        let closed = quads_of(&mut s, BOX.0, BOX.1);
        assert!(closed.iter().any(resting), "{id}: no edge is painted");
        assert!(closed.iter().any(|q| q.background == lit), "{id}");

        s.click(BOX.0, BOX.1);
        assert!(s.element(BOX.0, BOX.1).focused, "{id}: not editing");
        let typing = quads_of(&mut s, BOX.0, BOX.1);
        assert!(typing.iter().any(resting), "{id}: no edge while typing");
        let top = typing
            .iter()
            .rfind(|q| q.background.as_solid().is_some_and(|c| c.a == 1.));
        assert_eq!(top.map(|q| q.background), Some(lit), "{id}: the field");
        let accent = |a| Background::from(colors::paint(t.accent.accent).opacity(a));
        assert!(
            typing.iter().any(|q| q.background == accent(0.3)),
            "{id}: the selection is gone"
        );
        // The caret takes the text's colour.
        s.cx.simulate_keystrokes("right");
        s.cx.run_until_parked();
        let typing = quads_of(&mut s, BOX.0, BOX.1);
        let caret = typing
            .iter()
            .any(|q| q.background == Background::from(text) && q.bounds.size.width.0 == 2. * 2.);
        assert!(caret, "{id}: no caret in the digits' colour");
        // Escape gives the box the keyboard: its focus ring.
        s.cx.simulate_keystrokes("escape");
        s.cx.run_until_parked();
        let closed = quads_of(&mut s, BOX.0, BOX.1);
        assert!(
            closed.iter().any(|q| edged(q, focus.0)),
            "{id}: no focus ring"
        );
        assert!(!closed.iter().any(resting), "{id}: the edge and the ring");
        s.cx.update(|w, cx| w.blur(cx));
    }
}

#[test]
fn readout_text_reads_on_its_box() {
    for id in IDS {
        let r = theme(id).unwrap().readout;
        let got = contrast(r.text.rgb, r.background.rgb);
        assert!(got >= 4.5, "{id}: {got}");
    }
}

/// The quads as wide as a strip inside the mixer, by their left edge in
/// device pixels: each strip's panel, its edge and its bands (GPUI keeps
/// a split quad's whole bounds in each part).
fn panel_quads(s: &mut mixer_support::Setup) -> Vec<(i32, Vec<gpui::Quad>)> {
    let area = s.area();
    let width = vizdaw_app::mixer::layout::StripLayout::WIDTH as f32;
    s.cx.update(|w, _| {
        let scale = w.scale_factor();
        let area = area.scale(scale);
        let mut by_left: std::collections::BTreeMap<i32, Vec<gpui::Quad>> = Default::default();
        for q in w.painted_quads() {
            if (q.bounds.size.width.0 - width * scale).abs() < 0.01
                && area.intersect(&q.bounds) == q.bounds
            {
                by_left
                    .entry(q.bounds.origin.x.0.round() as i32)
                    .or_default()
                    .push(q);
            }
        }
        by_left.into_iter().collect()
    })
}

/// Before the bands: 9 quads a strip (the panel split in five, its edge in
/// four), 5 in the square themes. The limit is that plus a band for each
/// of Synth's banded rows (EQ, inserts, MIDI FX, sends, pan): 5 more.
#[gpui::test]
fn a_panel_keeps_to_its_budget(cx: &mut TestAppContext) {
    let mut s = mixer_support::setup(cx, vizdaw_app::testing::mixer_fake());
    for id in IDS {
        let t = drawn_in(&mut s, id);
        let before = if t.radius.m > 0. { 9 } else { 5 };
        let banded = t.styles.panel_bands == PanelBands::Banded;
        let strips = panel_quads(&mut s);
        assert_eq!(strips.len(), 3, "{id}: {strips:?}");
        let bands = |q: &[gpui::Quad], c: vizdaw_app::theme::Color| {
            q.iter()
                .filter(|q| q.background == Background::from(colors::paint(c)))
                .count()
        };
        // Synth (a MIDI track plays through it: MIDI FX), Bus 1, Master
        // (no sends, no pan).
        for ((_, q), (name, dark, light)) in
            strips
                .iter()
                .zip([("Synth", 4, 1), ("Bus 1", 3, 1), ("Master", 2, 0)])
        {
            let (dark, light) = if banded { (dark, light) } else { (0, 0) };
            let most = before + if banded { 5 } else { 0 };
            assert!(
                q.len() <= most,
                "{id}, {name}: {} quads, at most {most}",
                q.len()
            );
            assert_eq!(q.len(), before + dark + light, "{id}, {name}");
            // The bands' own colours (clear in a plain theme, so only the
            // count above speaks for those).
            if banded {
                assert_eq!(bands(q, t.band.dark), dark, "{id}, {name}: dark bands");
                assert_eq!(bands(q, t.band.light), light, "{id}, {name}: light bands");
            }
            // The panel is painted in its fill.
            assert!(
                q.iter().any(|q| q.background == panel_fill(t)),
                "{id}, {name}: no panel in {:?}",
                panel_fill(t)
            );
        }
    }
}

/// A MIDI strip has the dark bands behind its MIDI FX and pan (Swift
/// `MidiStripCells`); a VCA column has none.
#[gpui::test]
fn midi_strips_have_their_bands_and_vcas_none(cx: &mut TestAppContext) {
    use vizdaw_app::testing::{ext_dest, groups_fake, vca_row};
    let f = groups_fake(vec![vca_row(9, "Drums", &[2, 3], -3.0)], vec![]);
    f.set_destinations(vec![ext_dest(
        7,
        "Juno",
        vizdaw_ffi::mixer::MidiMixRow::default(),
    )]);
    let mut s = mixer_support::setup(cx, f);
    let t = drawn_in(&mut s, "console");
    let strips = panel_quads(&mut s);
    let scale = s.cx.update(|w, _| w.scale_factor());
    for (fader, dark) in [("Fader of Juno", 2), ("Fader of VCA Drums", 0)] {
        let x = f32::from(s.element("slider", fader).bounds.center().x) * scale;
        let (left, q) = strips
            .iter()
            .rev()
            .find(|(left, _)| *left as f32 <= x)
            .unwrap_or_else(|| panic!("no column under {fader}"));
        let paint = |c| Background::from(colors::paint(c));
        let count = |c| q.iter().filter(|q| q.background == paint(c)).count();
        assert_eq!(count(t.band.dark), dark, "{fader} at {left}");
        assert_eq!(count(t.band.light), 0, "{fader} at {left}");
        assert_eq!(q.len(), 9 + dark, "{fader} at {left}");
    }
}

#[test]
fn consoles_panel_is_a_gradient() {
    let t = theme("console").unwrap();
    let g = down(t.relief.panel_top, t.relief.panel_bottom);
    assert_eq!(panel_fill(t), g);
    for id in IDS.iter().filter(|i| **i != "console") {
        let t = theme(id).unwrap();
        let raised = colors::paint(t.surface.raised);
        assert_eq!(panel_fill(t), Background::from(raised), "{id}");
    }
}

/// The strip's text and the fader's scale on the panel's two ends and on
/// both bands in a banded theme, on the raised panel elsewhere.
#[test]
fn strip_text_reads_on_every_surface_under_it() {
    let mut least = f32::MAX;
    for id in IDS {
        let t = theme(id).unwrap();
        let under = if t.styles.panel_bands == PanelBands::Banded {
            vec![
                ("panelTop", t.relief.panel_top),
                ("panelBottom", t.relief.panel_bottom),
                ("band.light", t.band.light),
                ("band.dark", t.band.dark),
            ]
        } else {
            vec![("surface.raised", t.surface.raised)]
        };
        for (where_, bg) in under {
            assert_eq!(bg.alpha, 255, "{id}: {where_} is opaque");
            for (what, ink) in [
                ("text.primary", t.text.primary),
                ("text.secondary", t.text.secondary),
                ("fader.scale", t.fader.scale),
            ] {
                let got = contrast(ink.rgb, bg.rgb);
                least = least.min(got);
                assert!(got >= 4.5, "{id}: {what} on {where_}: {got}");
            }
        }
    }
    assert!(least >= 5.2, "{least}");
}

/// The groups' mixer with a strip, a VCA and a MIDI strip all named "Lead
/// Vox": the strip (2, Kick's place) in group Drums with Snare, an EQ, two
/// inserts, a pre-fader send and a disabled send to Bus 1; the VCA over
/// both; the MIDI strip an external destination.
fn legends_fake() -> vizdaw_app::testing::FakeSession {
    use vizdaw_app::testing::{ext_dest, group_row, groups_fake, slot_row, vca_row};
    use vizdaw_ffi::mixer::SendRow;
    let f = groups_fake(
        vec![vca_row(9, "Lead Vox", &[2, 3], -3.0)],
        vec![group_row(1, "Drums", &[2, 3])],
    );
    f.edit_mixer(|m| {
        let s = &mut m.strips[0];
        s.name = "Lead Vox".into();
        s.kind_label = "Audio: Out 1".into();
        s.eq = Some(slot_row(40, "Tone"));
        let mut off = slot_row(42, "Room");
        off.bypass = true;
        s.inserts = vec![slot_row(41, "Squash"), off];
        s.sends = vec![
            SendRow {
                target: 5,
                level_db: -6.0,
                pre_fader: true,
                enabled: true,
            },
            SendRow {
                target: 5,
                level_db: -12.0,
                pre_fader: false,
                enabled: false,
            },
        ];
    });
    f.set_destinations(vec![ext_dest(
        7,
        "Lead Vox",
        vizdaw_ffi::mixer::MidiMixRow::default(),
    )]);
    f
}

/// `text` in theme `id`'s label case (Swift `stripLabel`).
fn cased(id: &str, text: &str) -> String {
    match id {
        "classic-light" | "studio-dark" => text.to_owned(),
        "flat" => text.to_lowercase(),
        _ => text.to_uppercase(),
    }
}

/// The name and kind as drawn: the strip's in `drawn()`, the VCA's and
/// the MIDI strip's in their own lists.
#[gpui::test]
fn strip_legends_are_drawn_in_the_themes_case(cx: &mut TestAppContext) {
    let mut s = mixer_support::setup(cx, legends_fake());
    let names = [
        "Lead Vox", "Lead Vox", "lead vox", "LEAD VOX", "LEAD VOX", "LEAD VOX",
    ];
    for (id, name) in IDS.into_iter().zip(names) {
        drawn_in(&mut s, id);
        let v = s.view();
        let (strip, vca, midi) = v.read_with(&s.cx, |v, _| {
            let strip = v.drawn().iter().find(|l| l.strip == 2).cloned();
            (strip, v.vca_legends().to_vec(), v.midi_legends().to_vec())
        });
        let strip = strip.expect("Lead Vox drawn");
        assert_eq!(
            strip.legends,
            (name.to_owned(), cased(id, "Audio: Out 1")),
            "{id}: the strip"
        );
        assert_eq!(
            vca,
            [(9, (name.to_owned(), cased(id, "VCA \u{b7} 2 members")))],
            "{id}: the VCA"
        );
        assert_eq!(
            midi,
            [(7, (name.to_owned(), cased(id, "MIDI")))],
            "{id}: the MIDI strip"
        );
    }
}

/// What is drawn changes, what is recorded doesn't: every element's path,
/// role, label, value and enabled state are Classic Light's in the others.
#[gpui::test]
fn the_tree_is_the_same_in_every_theme(cx: &mut TestAppContext) {
    let mut s = mixer_support::setup(cx, legends_fake());
    // Wide enough that the transport bar folds nothing in any theme: its
    // readouts take the theme's type (slice 10t Task 7).
    s.cx.simulate_resize(size(px(2400.), px(900.)));
    s.cx.run_until_parked();
    let tree = |s: &mut mixer_support::Setup| {
        s.elements()
            .into_iter()
            .map(|e| (e.path, e.role, e.label, e.value, e.enabled))
            .collect::<Vec<_>>()
    };
    drawn_in(&mut s, "classic-light");
    let want = tree(&mut s);
    // What the fake shows is in it, as typed.
    for (role, label, value) in [
        ("text", "Lead Vox", None),
        ("text", "Audio: Out 1", None),
        ("text", "VCA Lead Vox", None),
        ("text", "VCA \u{b7} 2 members", None),
        ("text", "MIDI", None),
        ("text", "PRE", None),
        ("menu", "Group Drums", Some("Drums")),
    ] {
        assert!(
            want.iter()
                .any(|(_, r, l, v, _)| r == role && l == label && v.as_deref() == value),
            "no {role} {label:?} ({value:?}) in {want:#?}"
        );
    }
    for id in IDS.into_iter().skip(1) {
        drawn_in(&mut s, id);
        let got = tree(&mut s);
        let first = want.iter().zip(&got).find(|(a, b)| a != b);
        assert!(
            first.is_none() && want.len() == got.len(),
            "{id}: first difference {first:#?} ({} against {})",
            got.len(),
            want.len()
        );
    }
}

/// In Console the name is drawn in capitals; its rename field starts from
/// the name as typed, and Return with it unchanged renames nothing.
#[gpui::test]
fn a_rename_starts_from_the_typed_name(cx: &mut TestAppContext) {
    let f = vizdaw_app::testing::mixer_fake();
    f.edit_mixer(|m| m.strips[0].name = "Lead Vox".into());
    let mut s = mixer_support::setup(cx, f);
    drawn_in(&mut s, "console");
    s.double_click("text", "Lead Vox");
    let field = s.element("textfield", vizdaw_gpui::mixer_view::NAME);
    assert_eq!(field.value.as_deref(), Some("Lead Vox"));
    assert!(field.focused);
    s.cx.simulate_keystrokes("enter");
    s.cx.run_until_parked();
    assert!(
        !s.fake.calls().iter().any(|c| c.starts_with("rename_strip")),
        "{:?}",
        s.fake.calls()
    );
    assert!(s.find("textfield", vizdaw_gpui::mixer_view::NAME).is_none());
    assert!(s.find("text", "Lead Vox").is_some());
}

/// With the mixer drawn, the legends take the technical family in Console,
/// none in Flat, and the technical one again after switching back; an
/// element given a legend type carries it.
#[gpui::test]
fn the_font_follows_the_theme(cx: &mut TestAppContext) {
    use gpui::Styled as _;
    use vizdaw_gpui::fonts;
    use vizdaw_gpui::legend::{Typed, current_family, set_installed};
    let mut s = mixer_support::setup(cx, vizdaw_app::testing::mixer_fake());
    set_installed(&[fonts::TECHNICAL[0]]);
    for (id, want) in [
        ("console", Some(fonts::TECHNICAL[0])),
        ("flat", None),
        ("console", Some(fonts::TECHNICAL[0])),
    ] {
        let t = drawn_in(&mut s, id);
        assert_eq!(current_family(), want, "{id}");
        let mut el = gpui::div().legend_type(t.type_scale.body, None);
        let got = el.style().text.font_family.as_ref().map(|f| f.as_ref());
        assert_eq!(got, want, "{id}: the family set on the element");
    }
}

/// Headings take the theme's case: lower case in Flat, capitals elsewhere.
#[gpui::test]
fn headings_follow_the_theme(cx: &mut TestAppContext) {
    use vizdaw_gpui::mixer_view::heading_text;
    app(cx);
    use_theme(cx, "flat");
    assert_eq!(heading_text("MIDI FX"), "midi fx");
    use_theme(cx, "console");
    assert_eq!(heading_text("MIDI FX"), "MIDI FX");
    use_theme(cx, "classic-light");
    assert_eq!(heading_text("Inserts"), "INSERTS");
    let src =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mixer_view.rs"))
            .unwrap();
    assert!(!code_of(&src).contains("to_uppercase()"));
    assert!(code_of(&src).contains(".child(heading_text(text))"));
}

/// `src` without its comments.
fn code_of(src: &str) -> String {
    src.lines()
        .map(|l| l.split("//").next().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// No strip draws a name or kind as typed: each draws the parts' drawn
/// legend (the typed text stays for the tree, renames and menus), and the
/// group tag is a legend face.
#[test]
fn no_strip_draws_a_typed_legend() {
    let typed = [
        "s.name",
        "s.kind_label",
        "v.name",
        "v.kind_line",
        "x.name",
        "x.kind_label",
        "g.name",
    ];
    let mut bad = vec![];
    for file in ["mixer_view.rs", "vca_strip.rs", "midi_strip.rs"] {
        let src =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file))
                .unwrap();
        let code = code_of(&src);
        for t in typed {
            for open in [".child(", ".child(&"] {
                let needle = format!("{open}{t}");
                for (at, _) in code.match_indices(&needle) {
                    let next = code[at + needle.len()..].chars().next();
                    if !next.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        bad.push(format!("{file}: {needle}"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
    let src =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mixer_view.rs"))
            .unwrap();
    let tag = src
        .split("fn group_tag(")
        .nth(1)
        .and_then(|r| r.split("\nfn ").next())
        .expect("group_tag");
    assert!(tag.contains("legend_menu_face("), "the group tag");
}

/// The readouts' value and label read on their fill. EG13's label is
/// Swift's own pair at 4.31:1: the token stays (a backlog row).
#[test]
fn the_readouts_read_in_every_theme() {
    use vizdaw_app::transport::ReadoutLook;
    for id in IDS {
        let look = ReadoutLook::of(theme(id).unwrap());
        let value = contrast(look.value, look.fill);
        assert!(value >= 4.5, "{id}: value {value}");
        let label = contrast(look.label, look.fill);
        let floor = if id == "eg13" { 4.3 } else { 4.5 };
        assert!(label >= floor, "{id}: label {label}");
    }
}

/// The track headers take the type scale (Swift `LaneHeaderView`): the
/// name in body, medium; the input and routing rows in label at the
/// theme's weight; the M, S, R and monitor toggles in caption, bold. The
/// rows draw from `header_type`, and no fixed size is left in them.
#[test]
fn track_headers_take_the_type_scale() {
    use vizdaw_app::theme::{TypeStyle, TypeWeight};
    use vizdaw_gpui::track_headers::header_type;
    let style = |size: f32, weight: TypeWeight| TypeStyle { size, weight };
    for id in IDS {
        let t = theme(id).unwrap();
        let h = header_type(t);
        let s = &t.type_scale;
        assert_eq!(h.name, style(s.body.size, TypeWeight::Medium), "{id}");
        assert_eq!(h.rows, s.label, "{id}");
        assert_eq!(h.toggles, style(s.caption.size, TypeWeight::Bold), "{id}");
        // The sizes the plan read from the themes.
        let rows = match id {
            "flat" => TypeWeight::Semibold,
            "symbiotic" => TypeWeight::Bold,
            _ => TypeWeight::Medium,
        };
        assert_eq!(h.name, style(13., TypeWeight::Medium), "{id}");
        assert_eq!(h.rows, style(11., rows), "{id}");
        assert_eq!(h.toggles, style(10., TypeWeight::Bold), "{id}");
    }
    for file in ["track_headers.rs", "routing_picker.rs"] {
        let src =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file))
                .unwrap();
        let code = code_of(&src);
        for fixed in [".text_sm()", ".text_xs()"] {
            assert!(!code.contains(fixed), "{file}: {fixed}");
        }
        assert!(
            code.contains("header_type("),
            "{file} draws from header_type"
        );
    }
}

/// Every `.rs` file under `dir`.
fn rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// True when `code` holds `needle` as whole words: not the start of a
/// longer name, and not the tail of one.
fn reads(code: &str, needle: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(needle).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + needle.len()..].chars().next();
        let starts_word = needle.starts_with(|c: char| !ident(c)) || !before.is_some_and(ident);
        let ends_word = needle.ends_with(|c: char| !ident(c)) || !after.is_some_and(ident);
        starts_word && ends_word
    })
}

/// Each style a theme names is read by code that draws it: outside
/// `theme.rs`, which only declares them, the code of the app and GPUI
/// crates holds one of the reads listed here. A style nothing reads is a
/// choice in the theme data that changes nothing on screen. The list is
/// the fields of `ThemeStyles` (read from `theme.rs`) plus `knob_finish`
/// and `has_relief`, which the theme carries beside them.
#[test]
fn every_style_is_drawn() {
    // (style, the texts by which drawing code reads it).
    let reads_of: [(&str, &[&str]); 9] = [
        ("labels", &["styles.labels", ".legend(", ".heading("]),
        ("corners", &["styles.corners"]),
        ("panel_bands", &["styles.panel_bands"]),
        ("knob_skirt", &["styles.knob_skirt"]),
        ("cap_style", &["styles.cap_style"]),
        ("tile", &["styles.tile"]),
        ("legend_family", &["styles.legend_family"]),
        ("has_relief", &[".has_relief()"]),
        ("knob_finish", &[".knob_finish"]),
    ];
    // Declared, never read: no built-in theme chooses `number_family`'s
    // other value, so the number box draws every theme's readout one way.
    let unread = ["number_family"];

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let theme_rs = root.join("vizdaw-app/src/theme.rs");
    // The fields of `ThemeStyles`: a new style must be listed here.
    let declared = std::fs::read_to_string(&theme_rs).unwrap();
    let body = declared
        .split("pub struct ThemeStyles {")
        .nth(1)
        .and_then(|r| r.split('}').next())
        .expect("ThemeStyles");
    let mut fields: Vec<&str> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pub "))
        .filter_map(|l| l.split(':').next())
        .collect();
    fields.sort();
    let mut listed: Vec<&str> = reads_of
        .iter()
        .map(|(s, _)| *s)
        .chain(unread)
        .filter(|s| !["has_relief", "knob_finish"].contains(s))
        .collect();
    listed.sort();
    assert_eq!(fields, listed, "ThemeStyles' fields and this list differ");

    let mut files = vec![];
    for krate in ["vizdaw-app", "vizdaw-gpui"] {
        rs_files(&root.join(krate).join("src"), &mut files);
    }
    let code: Vec<String> = files
        .iter()
        .filter(|f| !f.ends_with("vizdaw-app/src/theme.rs"))
        .map(|f| code_of(&std::fs::read_to_string(f).unwrap()))
        .collect();
    let never: Vec<&str> = reads_of
        .iter()
        .filter(|(_, texts)| !code.iter().any(|c| texts.iter().any(|t| reads(c, t))))
        .map(|(style, _)| *style)
        .collect();
    assert!(never.is_empty(), "read nowhere outside theme.rs: {never:?}");
}

/// Two strips alike but for their names, Audio 2 silenced by a solo
/// elsewhere (implicitly muted), before Synth, Bus 1 and Master.
fn solo_fake() -> vizdaw_app::testing::FakeSession {
    use vizdaw_app::testing::strip_row;
    use vizdaw_ffi::mixer::StripKindRow;
    let f = vizdaw_app::testing::mixer_fake();
    f.edit_mixer(|m| {
        let a1 = strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 });
        let mut a2 = strip_row(6, "Audio 2", StripKindRow::AudioPath { path: 2 });
        a2.solo_muted = true;
        m.strips.insert(0, a1);
        m.strips.insert(1, a2);
    });
    f
}

/// Every quad painted in the column under `fader`, from the column's
/// left, top to bottom.
fn column_quads(s: &mut mixer_support::Setup, fader: &str) -> Vec<gpui::Quad> {
    let x = s.element("slider", fader).bounds.center().x;
    let area = s.area();
    let width = vizdaw_app::mixer::layout::StripLayout::WIDTH as f32;
    s.cx.update(|w, _| {
        let scale = w.scale_factor();
        let x = f32::from(x) * scale;
        let area = area.scale(scale);
        // The column's panel: the strip-wide quad under the fader.
        let left = w
            .painted_quads()
            .into_iter()
            .filter(|q| (q.bounds.size.width.0 - width * scale).abs() < 0.01)
            .map(|q| q.bounds.origin.x.0)
            .filter(|l| *l <= x && x < l + width * scale)
            .fold(f32::NAN, f32::max);
        let column = Bounds::new(
            point(gpui::ScaledPixels(left), area.origin.y),
            size(gpui::ScaledPixels(width * scale), area.size.height),
        );
        let mut quads: Vec<gpui::Quad> = w
            .painted_quads()
            .into_iter()
            .filter(|q| column.intersect(&q.bounds) == q.bounds)
            .map(|mut q| {
                q.bounds.origin.x.0 -= left;
                q
            })
            .collect();
        quads.sort_by(|a, b| {
            (a.bounds.origin.y.0, a.bounds.origin.x.0, a.order)
                .partial_cmp(&(b.bounds.origin.y.0, b.bounds.origin.x.0, b.order))
                .unwrap()
        });
        quads
    })
}

/// A strip silenced by another's solo is dimmed in every theme: the whole
/// strip (panel, bands, controls, legends) at Swift's 0.5, its edge as it
/// was. Swift dimmed only the panel's fill, which Console's opaque
/// gradient hid and the light themes' near-equal surfaces hardly showed.
/// A playing strip is drawn as before.
#[gpui::test]
fn a_solo_muted_strip_is_dimmed_in_every_theme(cx: &mut TestAppContext) {
    let mut s = mixer_support::setup(cx, solo_fake());
    for id in IDS {
        let t = drawn_in(&mut s, id);
        let playing = column_quads(&mut s, "Fader of Audio 1");
        let silent = column_quads(&mut s, "Fader of Audio 2");
        assert_eq!(playing.len(), silent.len(), "{id}");
        // The strip's edge: as large as the panel and not its fill (GPUI
        // paints a square border in parts, each with the whole bounds).
        let edge = |q: &gpui::Quad| q.bounds == playing[0].bounds && q.background != panel_fill(t);
        // The playing strip's panel is the theme's, at full strength.
        assert!(
            playing.iter().any(|q| q.background == panel_fill(t)),
            "{id}: the playing panel"
        );
        let mut halved = 0;
        for (p, d) in playing.iter().zip(&silent) {
            assert_eq!(p.bounds, d.bounds, "{id}");
            if edge(p) {
                assert_eq!(d.border_color, p.border_color, "{id}: the edge");
                assert_eq!(d.background, p.background, "{id}: the edge");
                continue;
            }
            assert_eq!(
                d.background,
                p.background.opacity(SOLO_DIMMED),
                "{id}: {:?}",
                p.bounds
            );
            assert_eq!(
                d.border_color,
                p.border_color.opacity(SOLO_DIMMED),
                "{id}: {:?}",
                p.bounds
            );
            halved += 1;
        }
        // The panel and the controls on it (the level box, M S R I, the
        // menus), not the panel alone.
        assert!(halved > 10, "{id}: {halved}");
    }
}

/// What the dimming shows: the strip's name drawn at Swift's 0.5 over the
/// panel at 0.5 over the mixer's background, against the name on a
/// playing strip, is a contrast of at least 1.3 in every theme (2.69 to
/// 4.73). The panel alone at 0.5, as Swift dimmed it, was 1.06 to 1.13.
#[test]
fn a_dimmed_legend_stands_apart_from_a_playing_one() {
    use vizdaw_gpui::appearance::composite;
    for id in IDS {
        let t = theme(id).unwrap();
        // Console's legends sit on its gradient: its top is under the name.
        let panel = if t.relief.panel_top.alpha > 0 {
            t.relief.panel_top.rgb
        } else {
            t.surface.raised.rgb
        };
        let under = composite(panel, SOLO_DIMMED, t.surface.panel.rgb);
        let playing = t.text.primary.rgb;
        let silent = composite(playing, SOLO_DIMMED, under);
        let got = contrast(playing, silent);
        assert!(got >= 1.3, "{id}: {got}");
    }
}
