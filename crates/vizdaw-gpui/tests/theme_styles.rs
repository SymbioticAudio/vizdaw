//! The themes' drawing styles (slice 10t): a hairline is drawn at the alpha
//! its token carries, legends take the theme's type, and a fader's cap its
//! style. Where the test platform renders nothing, the layers are read and
//! the scene's quads counted.

mod mixer_support;

use std::path::Path;
use std::sync::Arc;

use gpui::{Background, Bounds, Hsla, TestAppContext, point, px, rgb, size};
use serde_json::json;
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::FakeCore;
use vizdaw_app::theme::{CapStyle, Theme, theme};
use vizdaw_gpui::AppState;
use vizdaw_gpui::arrangement::colors;
use vizdaw_gpui::controls::fader::{self, CapLook};
use vizdaw_gpui::controls::relief::{Layer, down, shade};
use vizdaw_gpui::drum_grid::empty_cell_fill;
use vizdaw_gpui::legend::family;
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
        assert_eq!(tokens().separator, want, "{id}");
        let sep = colors::paint(t.surface.separator);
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
            {
                bad.push(format!("{}:{}", f.display(), n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn a_missing_family_is_never_set() {
    let t = |id| theme(id).unwrap();
    let mac = |f: &str| ["DIN Alternate", "Avenir Next Condensed"].contains(&f);
    assert_eq!(family(t("console"), &mac), Some("DIN Alternate"));
    assert_eq!(family(t("eg13"), &mac), Some("Avenir Next Condensed"));
    assert_eq!(family(t("symbiotic"), &mac), Some("Avenir Next Condensed"));
    assert_eq!(family(t("console"), &|f| f == "Barlow"), Some("Barlow"));
    assert_eq!(
        family(t("eg13"), &|f| f == "Nimbus Sans Narrow"),
        Some("Nimbus Sans Narrow")
    );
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
    use vizdaw_gpui::legend::{Typed, current_family, set_installed};
    app(cx);
    set_installed(&["DIN Alternate"]);
    for (id, want) in [
        ("classic-light", None),
        ("console", Some("DIN Alternate")),
        ("symbiotic", None),
    ] {
        use_theme(cx, id);
        assert_eq!(current_family(), want, "{id}");
        let mut style = gpui::div().legend_type(theme(id).unwrap().type_scale.label, None);
        let got = style.style().text.font_family.as_ref().map(|f| f.as_ref());
        assert_eq!(got, want, "{id}: the family set on the element");
    }
    // A new installed set drops the kept answers.
    set_installed(&["Avenir Next Condensed"]);
    use_theme(cx, "symbiotic");
    assert_eq!(current_family(), Some("Avenir Next Condensed"));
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

/// The quads GPUI paints for the fader `label` (it splits a rounded or
/// bordered layer into up to five).
fn quads_of(s: &mut mixer_support::Setup, label: &str) -> Vec<gpui::Quad> {
    let b = s.element("slider", label).bounds;
    s.cx.update(|w, _| {
        // Two points around, for a shadow or ring that reaches over.
        let b = b.dilate(px(2.)).scale(w.scale_factor());
        w.painted_quads()
            .into_iter()
            .filter(|q| b.intersect(&q.bounds) == q.bounds)
            .collect()
    })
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
        let t = use_theme(&mut s.cx, id);
        s.cx.update(|w, _| w.refresh());
        s.cx.run_until_parked();
        let labels = s.fader_labels();
        assert_eq!(labels.len(), 3, "{labels:?}");
        for label in labels {
            let painted = quads_of(&mut s, &label);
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
