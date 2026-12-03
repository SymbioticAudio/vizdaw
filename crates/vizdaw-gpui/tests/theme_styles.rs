//! The themes' drawing styles (slice 10t). Task 1: a hairline is drawn at
//! the alpha its token carries.

use std::path::Path;
use std::sync::Arc;

use gpui::{Hsla, TestAppContext};
use serde_json::json;
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::FakeCore;
use vizdaw_app::theme::{Theme, theme};
use vizdaw_gpui::AppState;
use vizdaw_gpui::arrangement::colors;
use vizdaw_gpui::drum_grid::empty_cell_fill;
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
