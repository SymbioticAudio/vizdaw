//! The editors, panes, headers and plug-in windows draw from the current
//! theme (slice 9b Task 4). GPUI's test platform paints nothing, so each
//! test reads the colour from the function the render calls.

use std::sync::Arc;

use gpui::TestAppContext;
use serde_json::json;
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeCore, lane_row, strip_row};
use vizdaw_app::theme::{Theme, theme};
use vizdaw_ffi::mixer::{StripColourRow, StripKindRow, SwatchRow};
use vizdaw_gpui::AppState;
use vizdaw_gpui::appearance::{colour_bars, contrast, region_name_ink};
use vizdaw_gpui::arrangement::colors;
use vizdaw_gpui::plugin_windows::window_colours;
use vizdaw_gpui::strip_palette::tokens;
use vizdaw_gpui::track_headers::{lane_bars, monitor_colours};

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
fn the_arrangement_takes_the_theme(cx: &mut TestAppContext) {
    app(cx);
    let light = use_theme(cx, "classic-light");
    assert_eq!(colors::canvas(), light.surface.inset.rgb);
    assert_eq!(colors::ruler(), light.surface.panel.rgb);
    assert_eq!(colors::separator(), colors::paint(light.surface.separator));
    assert_eq!(colors::label(), light.text.primary.rgb);
    assert_eq!(colors::tick(), light.text.secondary.rgb);
    assert_eq!(colors::playhead(), light.state.record.rgb);
    assert_eq!(colors::selection(), light.surface.selection.rgb);
    assert_eq!(colors::region_line(), light.graph.line.rgb);
    assert_eq!(colors::region_selected(), light.graph.handle_selected.rgb);
    assert_eq!(colors::reference(), light.swatch.purple.rgb);
    assert_eq!(colors::offline(), light.state.offline.rgb);
    // The grid is graph.grid with its own alpha; beats a 0.35 of it.
    assert_eq!(colors::bar_line(), colors::paint(light.graph.grid));
    assert_eq!(
        colors::bar_line().a,
        f32::from(light.graph.grid.alpha) / 255.
    );
    assert!((colors::beat_line().a - colors::bar_line().a * 0.35).abs() < 1e-4);
    // A region's fill is graph.fill at its own alpha (opaque here).
    assert_eq!(colors::region_fill(), colors::paint(light.graph.fill));
    assert_eq!(colors::region_fill().a, 1.0);
    let dark = use_theme(cx, "studio-dark");
    assert_eq!(colors::canvas(), dark.surface.inset.rgb);
    assert_ne!(colors::canvas(), light.surface.inset.rgb);
    assert_eq!(colors::bar_line(), colors::paint(dark.graph.grid));
    assert_eq!(colors::region_fill(), colors::paint(dark.graph.fill));
    assert!(
        colors::region_fill().a < 0.5,
        "Studio Dark's fill is translucent"
    );
    assert_ne!(colors::region_fill(), colors::paint(light.graph.fill));
    // An unknown saved id draws Classic Light.
    use_prefs(cx, json!({"theme": "no-such-theme"}));
    assert_eq!(colors::canvas(), light.surface.inset.rgb);
}

/// `ET/ThemeScanTests.swift:299-310`, README 224: the Audio Editor's
/// roles (`E/EditorTheme.swift:162-173`).
#[gpui::test]
fn the_audio_editor_takes_the_theme(cx: &mut TestAppContext) {
    use vizdaw_gpui::audio_editor::canvas::colours;
    app(cx);
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let t = use_theme(cx, id);
        assert_eq!(colours::wave(), colors::paint(t.graph.line), "{id}");
        assert_eq!(colours::scale_line(), colors::paint(t.graph.grid), "{id}");
        assert_eq!(colours::handle(), colors::paint(t.graph.handle), "{id}");
        // The arrangement's handles are the same colour.
        assert_eq!(colors::handle(), colours::handle(), "{id}");
        assert_eq!(colors::gain_line(), colors::paint(t.control.gain), "{id}");
        assert_eq!(
            colours::handle_selected(),
            colors::paint(t.graph.handle_selected),
            "{id}"
        );
        assert_eq!(colours::envelope(), colors::paint(t.graph.handle), "{id}");
        assert_eq!(
            colours::wave_outside(),
            colors::paint(t.text.disabled),
            "{id}"
        );
        assert_eq!(colours::clip(), colors::paint(t.meter.clip), "{id}");
        assert_eq!(colours::scale_text(), t.text.secondary.rgb, "{id}");
        assert_eq!(colours::outside(), colors::paint(t.surface.panel), "{id}");
    }
    let a = use_theme(cx, "classic-light");
    let b = use_theme(cx, "studio-dark");
    assert_ne!(colors::paint(a.graph.line), colors::paint(b.graph.line));
    assert_eq!(colours::wave(), colors::paint(b.graph.line));
}

#[gpui::test]
fn the_piano_roll_keys_take_the_theme(cx: &mut TestAppContext) {
    app(cx);
    for id in ["classic-light", "studio-dark", "console", "eg13"] {
        let t = use_theme(cx, id);
        assert_eq!(colors::white_key(), t.keys.white.rgb, "{id}");
        assert_eq!(colors::black_key(), t.keys.black.rgb, "{id}");
        assert_eq!(colors::key_label(), t.keys.black.rgb, "{id}");
        // The octave label is drawn on a white key: the contrast pair the
        // theme allows (keys.black on keys.white).
        assert!(
            contrast(colors::key_label(), colors::white_key()) >= 4.5,
            "{id}"
        );
        // The notes' track colours are the swatches, by index modulo 8.
        assert_eq!(colors::swatch(0), t.swatch.red.rgb, "{id}");
        assert_eq!(colors::swatch(5), t.swatch.blue.rgb, "{id}");
        assert_eq!(colors::swatch(8), t.swatch.red.rgb, "{id}");
    }
    let a = use_theme(cx, "classic-light");
    let b = use_theme(cx, "studio-dark");
    assert_ne!(a.keys.white.rgb, b.keys.white.rgb);
    assert_eq!(colors::white_key(), b.keys.white.rgb);
}

#[gpui::test]
fn region_names_read_on_the_regions_fill(cx: &mut TestAppContext) {
    app(cx);
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let t = use_theme(cx, id);
        let under = t.surface.inset.rgb;
        let ink = region_name_ink(
            t,
            t.graph.fill.rgb,
            f32::from(t.graph.fill.alpha) / 255.,
            under,
        );
        let drawn = vizdaw_gpui::appearance::composite(
            t.graph.fill.rgb,
            f32::from(t.graph.fill.alpha) / 255.,
            under,
        );
        assert!(
            contrast(ink, drawn) >= 4.5,
            "{id}: {ink:06x} on {drawn:06x}"
        );
    }
}

#[gpui::test]
fn colour_bars_off_hides_the_bars(cx: &mut TestAppContext) {
    app(cx);
    let lanes = vec![lane_row(1, "Kick", false), {
        let mut l = lane_row(2, "Pad", false);
        l.audio_out = Some(7);
        l
    }];
    let mut red = strip_row(10, "Pad", StripKindRow::AudioPath { path: 7 });
    red.colour = Some(SwatchRow::Red);
    let strips = vec![red];
    // On (the default): a track with a strip draws the strip's bar.
    use_prefs(cx, json!({"theme": "classic-light"}));
    assert!(colour_bars());
    let bars = lane_bars(&lanes, &[], &strips, colour_bars());
    assert_eq!(bars[0], None, "a track that plays nowhere has no bar");
    let bar = bars[1].expect("the Pad has a bar");
    let t = theme("classic-light").unwrap();
    assert_eq!(tokens().resolve(bar), gpui::rgb(t.swatch.red.rgb));
    let dark = use_theme(cx, "studio-dark");
    assert_eq!(tokens().resolve(bar), gpui::rgb(dark.swatch.red.rgb));
    // A track on an external-less MIDI destination takes the instrument cap.
    let mut midi = lane_row(3, "Keys", false);
    midi.midi_dest = Some(4);
    let b = lane_bars(&[midi], &[], &strips, true)[0].expect("midi dest");
    assert_eq!(
        tokens().resolve(b),
        tokens().cap(StripColourRow::Instrument)
    );
    // Off: no track has a bar, and the strips' flag is off.
    use_prefs(cx, json!({"theme": "classic-light", "colourBars": false}));
    assert!(!colour_bars());
    assert!(
        lane_bars(&lanes, &[], &strips, colour_bars())
            .iter()
            .all(Option::is_none)
    );
    // The theme choice kept it.
    use_theme(cx, "studio-dark");
    assert!(colour_bars());
}

/// Swift `EditorTheme.regionFill(tint:)` (owner G1 Q2): a region on a
/// track whose strip is red is filled with the red, as translucent as the
/// theme's region fill and at most 0.45; a track that plays nowhere takes
/// `graph.fill`. A reference block stays purple, and a muted block keeps
/// the 0.4 factor, tinted or not.
#[gpui::test]
fn a_region_takes_its_tracks_colour(cx: &mut TestAppContext) {
    use gpui::{Hsla, rgb};
    app(cx);
    let lanes = vec![lane_row(1, "Kick", false), {
        let mut l = lane_row(2, "Pad", false);
        l.audio_out = Some(7);
        l
    }];
    let mut red = strip_row(10, "Pad", StripKindRow::AudioPath { path: 7 });
    red.colour = Some(SwatchRow::Red);
    let tints = lane_bars(&lanes, &[], &[red], true);
    let (nowhere, pad) = (tints[0], tints[1]);
    assert_eq!(nowhere, None, "a track that plays nowhere has no tint");
    assert!(pad.is_some());
    for (id, alpha) in [
        ("classic-light", 0.45),
        ("studio-dark", f32::from(0x59u8) / 255.),
    ] {
        let t = use_theme(cx, id);
        let want = Hsla::from(rgb(t.swatch.red.rgb)).opacity(alpha);
        assert_eq!(colors::region_fill_of(pad), want, "{id}");
        assert_eq!(
            colors::region_fill_of(nowhere),
            colors::paint(t.graph.fill),
            "{id}"
        );
        assert_eq!(colors::region_fill_of(nowhere), colors::region_fill());
        // The block the regions sit in takes the same fill; muted, 0.4
        // of it.
        assert_eq!(colors::block_fill(false, false, pad), want, "{id}");
        assert_eq!(
            colors::block_fill(false, true, pad),
            want.opacity(colors::MUTED_ALPHA),
            "{id}"
        );
        assert_eq!(colors::MUTED_ALPHA, 0.4);
        // A reference block is purple at 0.30, whatever its track.
        let purple = Hsla::from(rgb(t.swatch.purple.rgb)).opacity(colors::REFERENCE_ALPHA);
        for tint in [nowhere, pad] {
            assert_eq!(colors::block_fill(true, false, tint), purple, "{id}");
            assert_eq!(
                colors::block_fill(true, true, tint),
                purple.opacity(0.4),
                "{id}"
            );
        }
    }
}

/// A region's waveform (`graph.line` at 0.65) shows on its fill as drawn
/// (the region over its block over the canvas), untinted and on every
/// swatch and strip-kind colour, in every theme: Swift's own pairs, the
/// least being Studio Dark's and Console's yellow (owner M45 looks at
/// them).
#[gpui::test]
fn waveforms_show_on_every_tint(cx: &mut TestAppContext) {
    use gpui::{Hsla, rgb};
    use vizdaw_gpui::appearance::composite;
    use vizdaw_gpui::strip_palette::Bar;
    app(cx);
    let swatches = [
        SwatchRow::Red,
        SwatchRow::Orange,
        SwatchRow::Yellow,
        SwatchRow::Green,
        SwatchRow::Teal,
        SwatchRow::Blue,
        SwatchRow::Purple,
        SwatchRow::Pink,
    ];
    let kinds = [
        StripColourRow::Channel,
        StripColourRow::Instrument,
        StripColourRow::AuxReturn,
        StripColourRow::Bus,
        StripColourRow::Master,
    ];
    let tints: Vec<Option<Bar>> = std::iter::once(None)
        .chain(swatches.map(|c| Some(Bar::Swatch(c))))
        .chain(kinds.map(|k| Some(Bar::Cap(k))))
        .collect();
    let mut least = vec![];
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let t = use_theme(cx, id);
        let canvas = t.surface.inset.rgb;
        let fill_alpha = f32::from(t.graph.fill.alpha) / 255.;
        for tint in &tints {
            let (colour, alpha) = match tint {
                None => (t.graph.fill.rgb, fill_alpha),
                Some(b) => {
                    let c = tokens().resolve(*b);
                    let c = ((c.r * 255.).round() as u32) << 16
                        | ((c.g * 255.).round() as u32) << 8
                        | (c.b * 255.).round() as u32;
                    (c, fill_alpha.min(0.45))
                }
            };
            // The function the drawing calls gives this fill.
            assert_eq!(
                colors::region_fill_of(*tint),
                Hsla::from(rgb(colour)).opacity(alpha),
                "{id} {tint:?}"
            );
            let block = composite(colour, alpha, canvas);
            let drawn = composite(colour, alpha, block);
            let wave = composite(t.graph.line.rgb, colors::WAVEFORM_ALPHA, drawn);
            let c = contrast(wave, drawn);
            least.push((c, format!("{id} {tint:?}")));
            assert!(c >= 1.6, "{id} {tint:?}: {c:.2}");
        }
    }
    assert_eq!(colors::WAVEFORM_ALPHA, 0.65);
    least.sort_by(|a, b| a.0.total_cmp(&b.0));
    eprintln!("the least waveform pairs: {:?}", &least[..4]);
}

#[gpui::test]
fn a_plugin_window_header_takes_the_theme(cx: &mut TestAppContext) {
    app(cx);
    let light = use_theme(cx, "classic-light");
    let c = window_colours();
    assert_eq!(c.background, light.surface.window.rgb);
    assert_eq!(c.header, light.surface.panel.rgb);
    assert_eq!(c.divider, colors::paint(light.surface.separator));
    assert_eq!(c.text, light.text.primary.rgb);
    assert_eq!(c.dim, light.text.secondary.rgb);
    assert_eq!(c.button, light.surface.raised.rgb);
    assert_eq!(c.fill, light.accent.accent.rgb);
    let dark = use_theme(cx, "studio-dark");
    let d = window_colours();
    assert_eq!(d.background, dark.surface.window.rgb);
    assert_ne!(c.background, d.background);
    assert_ne!(c.text, d.text);
}

#[gpui::test]
fn the_lit_monitor_button_reads_on_its_fill(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::MonitorModeRow;
    app(cx);
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let t = use_theme(cx, id);
        for m in [MonitorModeRow::Input, MonitorModeRow::Auto] {
            let (fill, ink) = monitor_colours(m);
            assert_eq!(ink, vizdaw_gpui::appearance::legend_on(t, fill), "{id}");
            assert!(
                contrast(ink, fill) >= 4.3,
                "{id} {m:?}: {}",
                contrast(ink, fill)
            );
        }
        // Off: the raised face with the secondary text, as M/S/R off.
        let (fill, ink) = monitor_colours(MonitorModeRow::Off);
        assert_eq!(
            (fill, ink),
            (t.surface.raised.rgb, t.text.secondary.rgb),
            "{id}"
        );
    }
}

/// Every file of `src` is scanned; no colour literal stays. The allow-list,
/// each with its reason: `strip_palette.rs` holds the hand-written Classic
/// Light table a test holds to the theme; `appearance.rs` has two lines,
/// the pure black and white inks of Swift's `swatchLegend` and
/// `regionNameInk`; and the transport bar's "on" fill is built from
/// the accent token's channels (alpha applied to a token).
#[test]
fn no_source_file_keeps_a_colour_literal() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut dirs = vec![src];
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
    files.retain(|f| !f.ends_with("strip_palette.rs"));
    let mut hits = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap();
            if f.ends_with("appearance.rs")
                && (code.contains("const PURE_BLACK: u32 = 0x000000;")
                    || code.contains("const PURE_WHITE: u32 = 0xffffff;"))
            {
                continue;
            }
            if f.ends_with("transport_bar.rs") && code.contains("Rgba { r, g, b, a: 0.18 }") {
                continue;
            }
            let hex = code.match_indices("0x").any(|(i, _)| {
                code[i + 2..]
                    .chars()
                    .take_while(|c| c.is_ascii_hexdigit() || *c == '_')
                    .count()
                    >= 6
            });
            let named = ["blue", "red", "green", "yellow", "white", "black"]
                .iter()
                .any(|n| {
                    code.match_indices(&format!("{n}()")).any(|(i, _)| {
                        !code[..i]
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_alphanumeric() || c == '_')
                    })
                });
            if hex
                || named
                || (code.contains("Rgba {") && !code.contains("-> Rgba {"))
                || (code.contains("Hsla {") && !code.contains("-> Hsla {"))
                || code.contains("hsla(")
                || code.replace("transparent_black()", "").contains("black()")
            {
                hits.push(format!("{}:{}: {}", f.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "colour literals: {hits:#?}");
}

#[gpui::test]
fn the_lit_mixer_toggles_read_on_their_fills(cx: &mut TestAppContext) {
    app(cx);
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let t = use_theme(cx, id);
        let s = tokens();
        for (name, fill) in [
            ("mute", s.state_mute),
            ("solo", s.state_solo),
            ("record", s.state_record),
            ("play", s.state_play),
            ("warning", s.state_warning),
            ("send", s.control_send),
        ] {
            let ink = s.legend_on(fill);
            assert_eq!(
                ink,
                gpui::rgb(vizdaw_gpui::appearance::legend_on(t, fill)),
                "{id} {name}"
            );
            let c = contrast(vizdaw_gpui::appearance::legend_on(t, fill), fill);
            assert!(c >= 4.3, "{id} {name}: {c}");
        }
    }
}

#[gpui::test]
fn the_selected_settings_tab_reads_on_the_accent(cx: &mut TestAppContext) {
    app(cx);
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let t = use_theme(cx, id);
        let (fill, ink) = vizdaw_gpui::settings_window::selected_tab_colours();
        assert_eq!(fill, t.accent.accent.rgb, "{id}");
        assert_eq!(ink, t.accent.on_accent.rgb, "{id}");
        let c = contrast(ink, fill);
        assert!(c >= 4.5, "{id}: {c}");
    }
}

/// The Step Editor takes the theme, its texts read on what they stand on,
/// and the line round the selected step shows on the steps' ground.
#[gpui::test]
fn the_step_editor_takes_the_theme(cx: &mut TestAppContext) {
    use vizdaw_app::step_editor::RowInk;
    use vizdaw_gpui::step_editor::{dashes, ink, selected_line, text_pairs};
    app(cx);
    for t in vizdaw_app::theme::themes() {
        let id = &t.id;
        use_theme(cx, id);
        assert_eq!(ink(RowInk::Bar), t.readout.text.rgb, "{id}");
        assert_eq!(ink(RowInk::Triplet), t.control.send.rgb, "{id}");
        // The pan colour does not show on two themes' steps.
        let drifting = match id.as_str() {
            "flat" | "symbiotic" => t.swatch.teal.rgb,
            _ => t.control.pan.rgb,
        };
        assert_eq!(ink(RowInk::Drifting), drifting, "{id}");
        let steps = t.readout.background.rgb;
        for row in [RowInk::Bar, RowInk::Triplet, RowInk::Drifting] {
            let c = contrast(ink(row), steps);
            // EG13's drifting rows keep the approved mockup's colour.
            let mockups = id == "eg13" && row == RowInk::Drifting;
            assert!(c >= 3. || mockups, "{id} {row:?}: {c}");
            let c = contrast(dashes(ink(row)), steps);
            assert!(c >= 3., "{id} {row:?}, a later pass: {c}");
        }
        let c = contrast(t.text.secondary.rgb, t.surface.window.rgb);
        assert!(c >= 3., "{id} the scroll bar: {c}");
        for (what, text, ground) in text_pairs() {
            let c = contrast(text, ground);
            assert!(c >= 4.5, "{id} {what}: {c}");
        }
        let c = contrast(selected_line(), t.readout.background.rgb);
        assert!(c >= 3., "{id} the selected step's line: {c}");
    }
}
