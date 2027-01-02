//! The icon table: which role each case has, which MIT file and set it
//! draws, and how the theme's stroke is written into the SVG.

use std::collections::HashSet;
use std::path::PathBuf;

use vizdaw_app::app_icon::{AppIcon, BRANDED, IconSet};
use vizdaw_app::editor::Tool;
use vizdaw_app::theme::theme_or_default;
use vizdaw_ffi::tracks::TrackKindRow;

use AppIcon::*;
use IconSet::{Angular as A, Standard as S};

/// Case, role, set, file (without `.svg`): the whole table.
const TABLE: &[(AppIcon, &str, IconSet, &str)] = &[
    (Warning, "status.warning", S, "warning"),
    (Problem, "status.problem", S, "alert-circle"),
    (Fault, "status.fault", A, "fault"),
    (
        FaultIndicator,
        "status.fault-indicator",
        A,
        "fault-indicator",
    ),
    (Info, "status.info", S, "info"),
    (Mixer, "view.mixer", S, "mixer"),
    (Add, "edit.add", S, "add"),
    (Remove, "edit.remove", A, "remove"),
    (Confirm, "edit.confirm", S, "check"),
    (Close, "edit.close", S, "close"),
    (ZoomIn, "view.zoom-in", A, "zoom-in"),
    (ZoomOut, "view.zoom-out", A, "zoom-out"),
    (Audio, "input.audio", A, "audio"),
    (DrumGrid, "editor.drum-grid", S, "drum-grid"),
    (PianoRoll, "editor.piano-roll", A, "piano-roll"),
    (List, "editor.list", S, "list"),
    (Muted, "status.audio-muted", S, "speaker-off"),
    (Loop, "mode.loop", S, "loop"),
    (Split, "view.split", S, "split-stacked"),
    (DiskSlow, "status.disk-slow", S, "drive-warning"),
    (Record, "transport.record", A, "record"),
    (Recording, "transport.recording", A, "recording"),
    (Expand, "view.expand", S, "expand"),
    (Collapse, "view.collapse", S, "collapse"),
    (MenuDown, "nav.down", S, "chevron-down"),
    (Arrow, "tool.arrow", S, "pointer"),
    (Pencil, "tool.pencil", S, "pencil"),
    (Eraser, "tool.eraser", S, "eraser"),
    (SplitTool, "tool.split", S, "razor"),
    (Modify, "tool.modify", S, "modify"),
    (LeftPane, "view.left-pane", S, "left-pane"),
    (BottomPane, "view.bottom-pane", S, "bottom-pane"),
    (RightPane, "view.right-pane", S, "right-pane"),
    (SettingsEditing, "settings.editing", S, "editing"),
    (SettingsKeys, "settings.keys", A, "settings-keys"),
    (SettingsAudio, "settings.audio", A, "settings-audio"),
    (SettingsRecording, "settings.recording", S, "recording"),
    (SettingsAutomation, "settings.automation", S, "automation"),
    (SettingsSurfaces, "settings.surfaces", S, "surfaces"),
    (SettingsAppearance, "settings.appearance", S, "appearance"),
    (SettingsPlugins, "settings.plugins", S, "plug"),
    (SettingsCoProducer, "app.co-producer", S, "co-producer"),
    (CoProducerBadge, "app.co-producer", S, "co-producer"),
    (Eq, "mixer.eq", S, "eq"),
    (Play, "transport.play", A, "play"),
    (Stop, "transport.stop", A, "stop"),
    (MidiLearn, "control.midi-learn", S, "midi-learn"),
    (
        ReturnToStart,
        "transport.return-to-zero",
        A,
        "return-to-zero",
    ),
    (Rewind, "transport.rewind", A, "rewind"),
];

/// The last twenty.
const TABLE_TAIL: &[(AppIcon, &str, IconSet, &str)] = &[
    (FastForward, "transport.fast-forward", A, "fast-forward"),
    (AudioTrack, "track.audio", S, "track-audio"),
    (InstrumentTrack, "track.instrument", S, "instrument"),
    (MidiTrack, "track.midi", S, "midi-plug"),
    (TempoInsert, "tempo.insert", S, "tempo-insert"),
    (MeterInsert, "meter.insert", S, "meter-insert"),
    (ShapeStraight, "shape.straight", S, "shape-straight"),
    (ShapeCurved, "shape.curved", S, "shape-curved"),
    (ShapeFlat, "shape.flat", S, "shape-flat"),
    (ShapeFree, "shape.free", S, "shape-free"),
    (ShapeRandom, "shape.random", S, "shape-random"),
    (ShapeOscillator, "shape.oscillator", S, "shape-oscillator"),
    (CurveStraight, "curve.straight", S, "curve-straight"),
    (CurveEaseIn, "curve.ease-in", S, "curve-ease-in"),
    (CurveEaseOut, "curve.ease-out", S, "curve-ease-out"),
    (CurveSCurve, "curve.s-curve", S, "curve-s"),
    (WaveSine, "wave.sine", S, "wave-sine"),
    (WaveSquare, "wave.square", S, "wave-square"),
    (WaveTriangle, "wave.triangle", S, "wave-triangle"),
    (WaveSaw, "wave.saw", S, "wave-saw"),
    (RecordOverdub, "record.overdub", S, "overdub"),
    (RecordReplace, "record.replace", S, "replace"),
    (Follow, "view.follow", S, "follow"),
    (LoopRange, "transport.loop-range", S, "loop-range"),
    (Exact, "editor.exact", S, "exact"),
    (LaneBend, "lane.bend", S, "bend"),
    (LaneExpression, "lane.expression", S, "expression"),
    (LaneKeyboard, "lane.keyboard", S, "keyboard-vertical"),
    (LaneTracks, "lane.tracks", S, "tracks"),
    (OpenWindow, "view.open-window", S, "open-window"),
    (Fit, "view.fit", S, "fit"),
    (ListColumns, "list.columns", S, "columns"),
    (ListInsert, "list.insert", S, "list-insert"),
    (Select, "tool.select", S, "select"),
    (SequenceNew, "sequence.new", S, "sequence-new"),
    (AddBus, "mixer.add-bus", S, "bus-add"),
    (Instruments, "mixer.instruments", S, "instrument"),
    (MonitorAuto, "monitor.auto", S, "monitor-auto"),
    (MonitorInput, "monitor.input", S, "monitor"),
    (MonitorOff, "monitor.off", S, "monitor-off"),
    (Locked, "track.locked", S, "lock"),
];

fn all_rows() -> Vec<(AppIcon, &'static str, IconSet, &'static str)> {
    TABLE.iter().chain(TABLE_TAIL.iter()).copied().collect()
}

fn dir(set: IconSet) -> PathBuf {
    let name = match set {
        IconSet::Standard => "standard",
        IconSet::Angular => "angular",
    };
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/icons")
        .join(name)
}

fn file(set: IconSet, name: &str) -> String {
    let path = dir(set).join(format!("{name}.svg"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every `stroke-width="…"` value in `svg`, in order.
fn widths(svg: &str) -> Vec<f32> {
    svg.split("stroke-width=\"")
        .skip(1)
        .map(|rest| rest[..rest.find('"').unwrap()].parse().unwrap())
        .collect()
}

#[test]
fn the_table_is_complete_and_each_case_has_its_role_set_and_file() {
    let rows = all_rows();
    assert_eq!(rows.len(), 90, "the table has one row per case");
    assert_eq!(AppIcon::ALL.len(), 90);
    let listed: Vec<AppIcon> = rows.iter().map(|r| r.0).collect();
    for &i in AppIcon::ALL {
        assert_eq!(
            listed.iter().filter(|&&c| c == i).count(),
            1,
            "{i:?} has exactly one row"
        );
    }
    for (icon, role, set, name) in rows {
        assert_eq!(icon.role(), role, "{icon:?} role");
        assert_eq!(icon.set(), set, "{icon:?} set");
        assert_eq!(icon.plain_source(), file(set, name), "{icon:?} file {name}");
    }
}

/// The icons a brand build draws from the owner's glyphs, with their files.
/// The Co-Producer tab of Settings keeps the standard link.
const BRAND: [(AppIcon, &str); 3] = [
    (Loop, "glyph-40.svg"),
    (SettingsAutomation, "glyph-05.svg"),
    (CoProducerBadge, "glyph-10.svg"),
];

#[test]
fn a_plain_build_has_the_mit_icons() {
    if BRANDED {
        return;
    }
    for &i in AppIcon::ALL {
        assert_eq!(i.source(), i.plain_source(), "{i:?}");
    }
    assert_eq!(Loop.source(), file(S, "loop"));
    assert_eq!(CoProducerBadge.source(), file(S, "co-producer"));
    assert_eq!(SettingsAutomation.source(), file(S, "automation"));
}

/// No assertion here prints an icon's text: the glyphs are all rights
/// reserved and must not reach a log.
#[test]
fn a_brand_build_has_the_glyphs_in_three_places() {
    if !BRANDED {
        return;
    }
    let dir = option_env!("VIZDAW_BRAND_ICONS").map(PathBuf::from);
    let dir = dir.expect("the folder this build read");
    for &i in AppIcon::ALL {
        match BRAND.iter().find(|(b, _)| *b == i) {
            Some((_, name)) => {
                let glyph = std::fs::read_to_string(dir.join(name)).unwrap();
                assert!(i.source() == glyph, "{i:?} is not {name}");
                assert!(i.source() != i.plain_source(), "{i:?} is the MIT icon");
            }
            None => assert!(i.source() == i.plain_source(), "{i:?} is not the MIT icon"),
        }
    }
}

#[test]
fn the_sets_are_the_owners() {
    let angular = [
        Fault,
        FaultIndicator,
        Remove,
        ZoomIn,
        ZoomOut,
        Audio,
        PianoRoll,
        Record,
        Recording,
        SettingsKeys,
        SettingsAudio,
        Play,
        Stop,
        ReturnToStart,
        Rewind,
        FastForward,
    ];
    for &i in AppIcon::ALL {
        let want = if angular.contains(&i) { A } else { S };
        assert_eq!(i.set(), want, "{i:?}");
    }
    let tools: Vec<&str> = Tool::ALL
        .iter()
        .map(|&t| AppIcon::of_tool(t).role())
        .collect();
    assert_eq!(
        tools,
        ["tool.arrow", "tool.pencil", "tool.eraser", "tool.split"]
    );
    assert_eq!(AppIcon::of_tool(Tool::Split), SplitTool);
    assert_eq!(AppIcon::of_tool(Tool::Arrow), Arrow);
    assert_eq!(AppIcon::of_track(TrackKindRow::Audio), AudioTrack);
    assert_eq!(AppIcon::of_track(TrackKindRow::Instrument), InstrumentTrack);
    assert_eq!(AppIcon::of_track(TrackKindRow::Midi), MidiTrack);
    assert_eq!(MidiTrack.role(), "track.midi");
    assert_eq!(SettingsCoProducer.role(), "app.co-producer");
    assert_eq!(InstrumentTrack.role(), "track.instrument");
    assert_eq!(Modify.role(), "tool.modify");
}

/// A role is held by one case, so a build that swaps the glyph of one
/// role leaves the rest alone; Co-Producer's tab and badge share theirs.
#[test]
fn each_case_has_a_role_of_its_own() {
    let mut roles: Vec<&str> = AppIcon::ALL.iter().map(|i| i.role()).collect();
    roles.sort_unstable();
    for role in roles.clone() {
        let held: Vec<AppIcon> = AppIcon::ALL
            .iter()
            .copied()
            .filter(|i| i.role() == role)
            .collect();
        if role == "app.co-producer" {
            assert_eq!(held, [SettingsCoProducer, CoProducerBadge]);
        } else {
            assert_eq!(held.len(), 1, "{role}: {held:?}");
        }
    }
}

#[test]
fn the_icon_pins_agree() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    let brand = read("../../scripts/brand-icons.sh");
    assert!(brand.contains(r#"tag="0.2.4""#));
    assert!(brand.contains(r#"commit="e6855b94026b6e1018a0e938293e159123effac4""#));
    let readme = read("assets/icons/README.md");
    assert!(readme.contains("symbiotic-design 0.2.4 (commit e6855b9)"));
    assert!(readme.contains(
        "`standard/razor.svg` (the Split tool) and `standard/lock.svg` (a locked track) are from symbiotic-design 0.2.5 (commit 503bf2f)"
    ));
    let notices = read("../../scripts/third-party-notices.sh");
    assert!(notices.contains("symbiotic-design 0.2.4, icons/standard and icons/angular"));
    assert!(notices.contains("razor.svg and lock.svg from 0.2.5"));
    assert!(notices.contains("ported from symbiotic-design 0.2.3"));
    for (name, text) in [("brand", brand), ("readme", readme), ("notices", notices)] {
        assert!(!text.contains("fe1e8fe"), "{name}");
        let old = text.matches("0.2.3").count();
        assert_eq!(old, usize::from(name == "notices"), "{name}");
    }
}

#[test]
fn every_copied_file_is_used_and_is_a_house_svg() {
    let mut used: HashSet<(IconSet, String)> = HashSet::new();
    for (_, _, set, name) in all_rows() {
        used.insert((set, name.to_string()));
    }
    // Each case's plain source is one of the files; each file is some case's.
    let mut on_disk = HashSet::new();
    for set in [S, A] {
        for entry in std::fs::read_dir(dir(set)).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let stem = name
                .strip_suffix(".svg")
                .unwrap_or_else(|| panic!("{name} is not an .svg"));
            on_disk.insert((set, stem.to_string()));
        }
    }
    assert_eq!(on_disk, used);
    assert_eq!(used.iter().filter(|(s, _)| *s == S).count(), 72);
    assert_eq!(used.iter().filter(|(s, _)| *s == A).count(), 16);
    for &i in AppIcon::ALL {
        let src = i.plain_source();
        let root = &src[src.find("<svg").unwrap()..src.find('>').unwrap()];
        assert!(root.contains(r#"viewBox="0 0 24 24""#), "{i:?} viewBox");
        assert!(root.contains(r#"stroke="currentColor""#), "{i:?} stroke");
        assert!(root.contains(r#"stroke-width="1.2""#), "{i:?} stroke-width");
    }
}

#[test]
fn the_stroke_follows_the_theme_and_the_size() {
    let s = theme_or_default("flat").icon_stroke;
    let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} != {b}");
    for (size, want) in [
        (8., 0.8),
        (16., 1.6),
        (20., 1.8),
        (24., 2.0),
        (28., 2.2),
        (32., 2.4),
        (64., 4.8),
    ] {
        near(s.width(size), want);
    }
    // Classic Light at 16: 1 pt is 1.5 units; a child's 1.71 keeps its ratio.
    let zoom = ZoomIn.svg(16., 1.);
    assert!(
        zoom.contains(r#"stroke-width="1.5""#) && zoom.contains(r#"stroke-width="2.1375""#),
        "{zoom}"
    );
    assert!(!zoom.contains(r#"stroke-width="1.2""#));
}

#[test]
fn every_stroke_is_its_source_value_times_the_ratio() {
    for &i in AppIcon::ALL {
        let (src, out) = (widths(i.source()), widths(&i.svg(16., 1.)));
        assert!(!src.is_empty(), "{i:?} has a stroke-width");
        assert_eq!(src.len(), out.len(), "{i:?}");
        for (a, b) in src.iter().zip(&out) {
            assert!((a * 1.25 - b).abs() < 1e-4, "{i:?}: {a} -> {b}");
        }
        // Another size and width: 24 pt wide at 48 is 12 units per point.
        for (a, b) in src.iter().zip(widths(&i.svg(48., 3.))) {
            assert!((a * 1.25 - b).abs() < 1e-4, "{i:?} at 48: {a} -> {b}");
        }
    }
}

#[test]
fn the_menu_pictures_map_every_kind() {
    use vizdaw_app::select_modify::{CurveKind, WaveKind};
    use vizdaw_app::strip_chart::{LineCurve, ShapeKind};
    assert_eq!(
        ShapeKind::ALL.map(AppIcon::of_shape),
        [
            ShapeStraight,
            ShapeCurved,
            ShapeFlat,
            ShapeFree,
            ShapeRandom,
            ShapeOscillator
        ]
    );
    assert_eq!(
        CurveKind::ALL.map(AppIcon::of_curve),
        [CurveStraight, CurveEaseIn, CurveEaseOut, CurveSCurve]
    );
    assert_eq!(
        LineCurve::ALL.map(AppIcon::of_line_curve),
        [CurveEaseIn, CurveEaseOut, CurveSCurve]
    );
    assert_eq!(
        WaveKind::ALL.map(AppIcon::of_wave),
        [WaveSine, WaveSquare, WaveTriangle, WaveSaw]
    );
    assert_eq!(AppIcon::of_record_mode(false), RecordOverdub);
    assert_eq!(AppIcon::of_record_mode(true), RecordReplace);
    use vizdaw_ffi::edit::MonitorModeRow as M;
    assert_eq!(
        [M::Auto, M::Input, M::Off].map(AppIcon::of_monitor),
        [MonitorAuto, MonitorInput, MonitorOff]
    );
}
