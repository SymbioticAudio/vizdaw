//! Swift `RegionStripTests`: the strip's lines, rects, hits and move.

mod support;

use std::collections::HashMap;

use vizdaw_app::arrangement::{Point, Rect, TimeAxis};
use vizdaw_app::editor::Snap;
use vizdaw_app::piano_roll::{
    RegionHit, RegionItem, RegionLane, RegionLine, SIDE, handle_hit, height, hit, lines,
    move_command, strip_label, title_covered,
};
use vizdaw_app::track_routing::NO_OUTPUT;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};

const Q: i64 = 15_360;
const A: LaneRef = LaneRef { seq: 3, lane: 40 };
const B: LaneRef = LaneRef { seq: 3, lane: 41 };
const C: LaneRef = LaneRef { seq: 3, lane: 42 };

fn region(id: u64, tick: i64) -> EventRow {
    let mut r = EventRow::blank(id, tick, EventKindRow::AudioRegion);
    r.duration = 2 * Q;
    r
}

fn lane(lane: LaneRef, output: Option<u64>, regions: Vec<EventRow>) -> RegionLane {
    RegionLane {
        lane,
        output,
        regions,
    }
}

fn axis() -> TimeAxis {
    TimeAxis::new(96., 0)
}

fn meter() -> Vec<MeterEntryRow> {
    vec![MeterEntryRow {
        tick: 0,
        num: 4,
        den: 4,
        sharps: 0,
        minor: false,
    }]
}

#[test]
fn one_line_per_output_path_in_lane_order_no_output_last() {
    let names = HashMap::from([(7, "Audio 1-2".to_owned())]);
    let ls = lines(
        &[
            lane(C, None, vec![region(9, 0)]),
            lane(A, Some(7), vec![region(2, Q), region(1, 0)]),
            lane(LaneRef { seq: 3, lane: 43 }, Some(8), vec![]),
            lane(B, Some(7), vec![region(3, 4 * Q)]),
        ],
        &names,
    );
    let titles: Vec<&str> = ls.iter().map(|l| l.title.as_str()).collect();
    assert_eq!(titles, ["Audio 1-2", NO_OUTPUT]);
    assert_eq!(ls[0].output, Some(7));
    let ids: Vec<u64> = ls[0].items.iter().map(|i| i.row.id).collect();
    assert_eq!(ids, [1, 2, 3], "time order across tracks");
    assert_eq!(ls[1].items[0].lane, C);
    let unnamed = lines(&[lane(A, Some(5), vec![region(1, 0)])], &HashMap::new());
    assert_eq!(unnamed[0].title, "Output 5");
    assert_eq!(height(0), 0.);
    assert_eq!(height(2), 45.);
}

/// Final review V1: the title is left out where a region covers it.
#[test]
fn the_line_title_gives_way_to_a_region() {
    let title = Rect {
        x: SIDE + 4.,
        y: 4.,
        width: 30.,
        height: 12.,
    };
    let early = RegionLine {
        output: Some(7),
        title: "Au".into(),
        items: vec![RegionItem {
            lane: A,
            row: region(1, 0),
        }],
    };
    let late = RegionLine {
        items: vec![RegionItem {
            lane: A,
            row: region(1, 8 * Q),
        }],
        ..early.clone()
    };
    assert!(title_covered(title, &early, 0, &axis()));
    assert!(!title_covered(title, &late, 0, &axis()));
}

#[test]
fn hits_find_buttons_and_regions() {
    let ls = lines(
        &[
            lane(A, Some(7), vec![region(1, Q)]),
            lane(C, None, vec![region(9, 0)]),
        ],
        &HashMap::new(),
    );
    let at = |x: f32, y: f32| hit(Point { x, y }, &ls, &axis());
    assert_eq!(at(10., 11.), RegionHit::Mute(7));
    assert_eq!(at(30., 11.), RegionHit::Solo(7));
    assert_eq!(at(10., 33.), RegionHit::None, "No Output has no buttons");
    assert_eq!(
        at(SIDE + 200., 11.),
        RegionHit::Region(RegionItem {
            lane: A,
            row: region(1, Q)
        })
    );
    assert_eq!(at(SIDE + 50., 11.), RegionHit::None);
    assert_eq!(at(10., 99.), RegionHit::None);
    assert_eq!(at(10., f32::NAN), RegionHit::None);
}

#[test]
fn a_region_drag_moves_it_snapping_its_start() {
    let bar = Snap {
        division: vizdaw_app::editor::Division::Bar,
        ..Snap::default()
    };
    let item = RegionItem {
        lane: A,
        row: region(1, Q),
    };
    assert_eq!(
        move_command(&item, 3 * Q, &bar, &meter()),
        Some(EditCommand::Event {
            edit: EventEdit::Move {
                events: vec![1],
                delta: 3 * Q,
                to_lane: None
            }
        })
    );
    let quarter = Snap::default();
    assert_eq!(
        move_command(&item, 100, &quarter, &meter()),
        None,
        "back on its quarter"
    );
}

#[test]
fn the_strip_label_says_offline() {
    assert_eq!(strip_label("Loop", false), "Loop");
    assert_eq!(strip_label("Loop", true), "Loop \u{2014} Offline");
    assert_eq!(strip_label("", true), "Offline");
}

#[test]
fn lines_omit_tracks_without_regions() {
    let ls = lines(
        &[lane(A, Some(7), vec![]), lane(B, None, vec![])],
        &HashMap::new(),
    );
    assert!(ls.is_empty());
}

#[test]
fn rects_and_buttons() {
    use vizdaw_app::piano_roll::{mute_rect, rect, solo_rect};
    let r = rect(&region(1, Q), 1, &axis());
    assert_eq!((r.x, r.y, r.width, r.height), (SIDE + 160., 24., 320., 18.));
    let mut tiny = region(2, 0);
    tiny.duration = 1;
    assert_eq!(rect(&tiny, 0, &axis()).width, 3.);
    assert_eq!(
        mute_rect(1),
        Rect {
            x: 4.,
            y: 25.,
            width: 18.,
            height: 16.
        }
    );
    assert_eq!(
        solo_rect(0),
        Rect {
            x: 24.,
            y: 3.,
            width: 18.,
            height: 16.
        }
    );
}

#[test]
fn region_out_fixture_routes_loop() {
    use vizdaw_app::DocSession;
    let f = support::region_out_fake();
    let l = f.lanes(3).unwrap();
    let loop_ = l.iter().find(|r| r.id == 33).unwrap();
    assert_eq!(loop_.audio_out, Some(7));
    assert_eq!(loop_.audio_out_name.as_deref(), Some("Audio 1-2"));
    assert_eq!(f.lane_events(3, 33).unwrap().events[0].id, 8);
}

// MARK: The app's reads and actions (Task 3)

use std::sync::Arc;

use support::{FakeSession, region_out_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::Modifiers;
use vizdaw_app::audio_editor::RegionHandle;
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, GESTURE_OPEN, Tool};
use vizdaw_app::piano_roll::{MOVE_REGION, NO_STRIP_MESSAGE, StripFrame, StripPointer};
use vizdaw_ffi::VizError;
use vizdaw_ffi::automation::GesturePhaseRow as Phase;
use vizdaw_ffi::events::AutomationTargetRow as Target;

const PANE: DetailSlot = DetailSlot::Pane;
const LOOP: LaneRef = LaneRef { seq: 3, lane: 33 };

/// Song's roll on `region_out_fake` (a sequence target shows Loop).
fn song() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(region_out_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(
        EditorTarget::Sequence { seq: 3 },
        Some(DetailEditorKind::PianoRoll),
    );
    (f, m)
}

fn frame(m: &DocumentModel) -> StripFrame {
    StripFrame {
        axis: TimeAxis::new(96., 0),
        lines: m.roll_region_lines_in(PANE),
    }
}

fn press_at(m: &mut DocumentModel, p: &mut StripPointer, f: &StripFrame, x: f32) {
    m.strip_mouse_down_in(PANE, p, f, Point { x, y: 11. }, 1, Modifiers::NONE);
}

#[test]
fn a_sequence_target_shows_region_lanes_and_their_output() {
    let (_, mut m) = song();
    let loop_lane = m
        .roll_region_lanes_in(PANE)
        .into_iter()
        .find(|l| l.lane == LOOP)
        .expect("Loop shown");
    assert_eq!(loop_lane.output, Some(7));
    let ids: Vec<u64> = loop_lane.regions.iter().map(|r| r.id).collect();
    assert_eq!(ids, [8]);
    assert!(m.roll_output_strips().is_empty(), "no mixer made by a read");
    assert_eq!(
        m.roll_region_lines_in(PANE)[0].title,
        "Audio 1-2",
        "the track's output name"
    );
    m.ensure_mixer();
    assert_eq!(m.roll_output_strips()[&7].id, 40);
}

#[test]
fn mute_and_solo_click_the_output_paths_strip() {
    let (f, mut m) = song();
    m.set_output_mute(7, true);
    m.set_output_solo(7, true);
    let phases: Vec<(Target, Phase)> = f.gestures().into_iter().map(|(t, p, _)| (t, p)).collect();
    let mute = Target::StripMute { strip: 40 };
    let solo = Target::StripSolo { strip: 40 };
    assert_eq!(
        phases,
        vec![
            (mute, Phase::Touch { value: Some(1.) }),
            (mute, Phase::Value { value: 1. }),
            (mute, Phase::Release),
            (solo, Phase::Touch { value: Some(1.) }),
            (solo, Phase::Value { value: 1. }),
            (solo, Phase::Release),
        ]
    );
    assert!(
        !f.calls()
            .iter()
            .any(|c| c.starts_with("mute") || c.starts_with("solo")),
        "no direct call"
    );
}

#[test]
fn an_output_click_whose_value_fails_still_releases() {
    let (f, mut m) = song();
    m.ensure_mixer();
    f.fail_next(
        "gesture_value",
        VizError::Model {
            message: "boom".into(),
        },
    );
    m.set_output_mute(7, true);
    let phases: Vec<Phase> = f.gestures().into_iter().map(|(_, p, _)| p).collect();
    assert_eq!(phases.first(), Some(&Phase::Touch { value: Some(1.) }));
    assert_eq!(phases.last(), Some(&Phase::Release));
}

#[test]
fn output_buttons_wait_for_an_open_drag() {
    let (f, mut m) = song();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    m.set_output_mute(7, true);
    assert!(f.gestures().is_empty());
    assert_eq!(m.status(), Some(GESTURE_OPEN));
}

#[test]
fn an_output_without_a_strip_says_so() {
    let (f, mut m) = song();
    m.set_output_solo(99, true);
    assert_eq!(m.status(), Some(NO_STRIP_MESSAGE));
    assert!(f.gestures().is_empty());
}

#[test]
fn a_click_selects_the_region_and_its_track() {
    let (_, mut m) = song();
    let f = frame(&m);
    let mut p = StripPointer::default();
    let at = Point {
        x: SIDE + 50.,
        y: 11.,
    };
    m.strip_mouse_down_in(PANE, &mut p, &f, at, 1, Modifiers::NONE);
    m.strip_mouse_up_in(PANE, &mut p, &f, at, Modifiers::NONE);
    assert_eq!(m.selection().events, vec![8]);
    assert_eq!(m.selection().lanes, vec![LOOP]);
    assert_eq!(m.roll_edit_lane_in(PANE), Some(LOOP), "Insert Into follows");
}

#[test]
fn a_drag_moves_the_pressed_region_snapped() {
    let (f, mut m) = song();
    // Snap stays ON (the default): the move lands on the grid.
    assert!(m.layout().snap.enabled);
    // Something else selected: the move is the pressed region's only.
    m.set_selection(vizdaw_ffi::selection::SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 31 }],
        events: vec![1],
    });
    let fr = frame(&m);
    let mut p = StripPointer::default();
    press_at(&mut m, &mut p, &fr, SIDE + 50.);
    m.strip_mouse_drag_in(
        PANE,
        &mut p,
        &fr,
        Point {
            x: SIDE + 213.,
            y: 11.,
        },
        Modifiers::NONE,
    );
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some(MOVE_REGION));
    m.strip_mouse_up_in(
        PANE,
        &mut p,
        &fr,
        Point {
            x: SIDE + 213.,
            y: 11.,
        },
        Modifiers::NONE,
    );
    let moved = match f.gesture_edits().last() {
        Some(EditCommand::Event {
            edit:
                EventEdit::Move {
                    events,
                    delta,
                    to_lane: None,
                },
        }) => {
            assert_eq!(events, &vec![8]);
            *delta
        }
        other => panic!("not a region move: {other:?}"),
    };
    // 163 points at 96 ticks a point, snapped from the region's start (0).
    let raw = 163 * 96;
    assert_eq!(moved, m.layout().snap.apply(raw, &meter()));
    assert_ne!(moved, raw, "the grid moved it");
    assert!(f.calls().contains(&format!("begin_edit({MOVE_REGION})")));
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
}

/// Swift `leavingTheWindowCancelsARegionMove`.
#[test]
fn leaving_the_roll_cancels_a_region_move() {
    let (f, mut m) = song();
    let fr = frame(&m);
    let mut p = StripPointer::default();
    press_at(&mut m, &mut p, &fr, SIDE + 50.);
    m.strip_mouse_drag_in(
        PANE,
        &mut p,
        &fr,
        Point {
            x: SIDE + 150.,
            y: 11.,
        },
        Modifiers::NONE,
    );
    assert!(p.moving());
    assert!(m.strip_cancel_in(PANE, &mut p));
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    m.strip_mouse_up_in(
        PANE,
        &mut p,
        &fr,
        Point {
            x: SIDE + 150.,
            y: 11.,
        },
        Modifiers::NONE,
    );
    assert!(m.gesture().is_none());
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

/// A strip cancel with no move of its own leaves another view's drag.
#[test]
fn cancelling_aborts_only_its_own_move() {
    let (f, mut m) = song();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    let mut p = StripPointer::default();
    assert!(!m.strip_cancel_in(PANE, &mut p));
    assert!(m.gesture().is_some());
    assert!(!f.calls().iter().any(|c| c == "abort_edit"));
}

/// Swift `aRegionMoveAppliesInExactMode`: no panel for the strip.
#[test]
fn a_region_move_applies_in_exact_mode() {
    let (f, mut m) = song();
    m.set_exact_mode(true);
    let fr = frame(&m);
    let mut p = StripPointer::default();
    press_at(&mut m, &mut p, &fr, SIDE + 50.);
    m.strip_mouse_drag_in(
        PANE,
        &mut p,
        &fr,
        Point {
            x: SIDE + 150.,
            y: 11.,
        },
        Modifiers::NONE,
    );
    m.strip_mouse_up_in(
        PANE,
        &mut p,
        &fr,
        Point {
            x: SIDE + 150.,
            y: 11.,
        },
        Modifiers::NONE,
    );
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
    assert!(!m.take_modify_present());
}

/// M in the side column clicks the line's strip.
#[test]
fn a_side_column_click_toggles_mute() {
    let (f, mut m) = song();
    m.ensure_mixer();
    let fr = frame(&m);
    let mut p = StripPointer::default();
    let at = Point { x: 10., y: 11. };
    m.strip_mouse_down_in(PANE, &mut p, &fr, at, 1, Modifiers::NONE);
    m.strip_mouse_up_in(PANE, &mut p, &fr, at, Modifiers::NONE);
    assert_eq!(
        f.gestures().first().map(|g| g.0),
        Some(Target::StripMute { strip: 40 })
    );
}

/// Song's roll with region 8 crossfaded (its fade in 12 000 frames of
/// 96 000: the X sits at SIDE + 80).
fn crossfaded() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(region_out_fake());
    let mut r = EventRow::blank(8, 0, EventKindRow::AudioRegion);
    r.duration = 61_440;
    r.media = Some(5);
    r.frames = 96_000;
    r.crossfade = true;
    r.fade_in.length = 12_000;
    r.overlap_with = Some(9);
    r.overlap_frames = 30_000;
    f.set_events(3, 33, vec![r]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(
        EditorTarget::Sequence { seq: 3 },
        Some(DetailEditorKind::PianoRoll),
    );
    (f, m)
}

fn at(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn begins(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("begin_edit("))
        .collect()
}

/// Swift `RegionHandleViewTests` (`:130-148`): the handles are the
/// Arrow's.
#[test]
fn the_strips_handles_need_the_arrow() {
    let (f, mut m) = song();
    let fr = frame(&m);
    // The gain band: the region's top edge, clear of the corners.
    let band = at(SIDE + 300., 3.);
    let found = handle_hit(band, &fr.lines, &fr.axis).expect("the gain band");
    assert_eq!(found.handle, RegionHandle::Gain);
    assert_eq!(found.row.id, 8);
    assert!(handle_hit(at(SIDE + 300., 11.), &fr.lines, &fr.axis).is_none());
    assert!(handle_hit(at(SIDE - 1., 3.), &fr.lines, &fr.axis).is_none());
    // The body is not a handle; `hit` never returns one.
    assert!(matches!(
        hit(band, &fr.lines, &fr.axis),
        RegionHit::Region(_)
    ));

    m.set_tool(Tool::Pencil);
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, band, 1, Modifiers::NONE);
    assert!(p.pressing());
    m.strip_mouse_drag_in(PANE, &mut p, &fr, at(band.x + 100., 3.), Modifiers::NONE);
    assert_eq!(begins(&f), ["begin_edit(Move Region)"]);
    assert!(p.readout().is_none());
    m.strip_cancel_in(PANE, &mut p);

    m.set_tool(Tool::Arrow);
    f.clear_calls();
    m.strip_mouse_down_in(PANE, &mut p, &fr, band, 1, Modifiers::NONE);
    m.strip_mouse_drag_in(PANE, &mut p, &fr, at(band.x, -17.), Modifiers::NONE);
    assert_eq!(begins(&f), ["begin_edit(Region Gain)"]);
    let (text, to) = p.readout().expect("the gain's readout");
    assert_eq!(text, "+5.0 dB");
    assert_eq!((to.x, to.y), (band.x + 12., 0.), "at the pointer, 18 above");
    m.strip_mouse_up_in(PANE, &mut p, &fr, at(band.x, -17.), Modifiers::NONE);
    assert!(p.readout().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
}

/// The strip's readout is for the gain only (Ruling 5).
#[test]
fn a_strip_crossfade_drag_has_no_readout() {
    let (f, mut m) = crossfaded();
    let fr = frame(&m);
    let x = at(SIDE + 80., 4.);
    assert_eq!(
        handle_hit(x, &fr.lines, &fr.axis).map(|h| h.handle),
        Some(RegionHandle::Crossfade)
    );
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, x, 1, Modifiers::NONE);
    m.strip_mouse_drag_in(PANE, &mut p, &fr, at(x.x + 20., 4.), Modifiers::NONE);
    assert_eq!(begins(&f), ["begin_edit(Crossfade)"]);
    assert!(p.readout().is_none());
    m.strip_mouse_up_in(PANE, &mut p, &fr, at(x.x + 20., 4.), Modifiers::NONE);
    assert!(p.readout().is_none());
}

/// A click on a handle selects the region and edits nothing.
#[test]
fn a_handle_click_selects_the_region() {
    let (f, mut m) = song();
    let fr = frame(&m);
    let band = at(SIDE + 300., 3.);
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, band, 1, Modifiers::NONE);
    m.strip_mouse_up_in(PANE, &mut p, &fr, band, Modifiers::NONE);
    assert_eq!(m.selection().events, [8]);
    assert!(begins(&f).is_empty());
}

/// Cancelling a strip handle drag leaves another view's gesture open.
#[test]
fn cancelling_a_strip_handle_drag_leaves_another_views_gesture() {
    let (f, mut m) = song();
    let fr = frame(&m);
    let band = at(SIDE + 300., 3.);
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, band, 1, Modifiers::NONE);
    m.strip_mouse_drag_in(PANE, &mut p, &fr, at(band.x, -17.), Modifiers::NONE);
    // Its own gesture goes; another view opens one.
    assert!(m.cancel_gesture());
    assert!(m.begin_gesture("Other", vec![(3, 31)]));
    f.clear_calls();
    assert!(m.strip_cancel_in(PANE, &mut p));
    assert!(p.readout().is_none());
    assert!(m.gesture().is_some_and(|g| g.label == "Other"));
    assert!(!f.calls().iter().any(|c| c == "abort_edit"));
    // The release does nothing to it either.
    m.strip_mouse_up_in(PANE, &mut p, &fr, at(band.x, -17.), Modifiers::NONE);
    assert!(m.gesture().is_some_and(|g| g.label == "Other"));
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

/// Swift's strip has no double-click rule (`RegionStripView.swift:205-211`):
/// a second press on a handle drags it, and a second click only selects
/// (⌥ resets the gain once: the second finds it at 0 dB).
#[test]
fn a_second_press_on_a_handle_still_drags_it() {
    let (f, mut m) = song();
    let fr = frame(&m);
    let band = at(SIDE + 300., 3.);
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, band, 2, Modifiers::NONE);
    m.strip_mouse_drag_in(PANE, &mut p, &fr, at(band.x, -17.), Modifiers::NONE);
    assert_eq!(begins(&f), ["begin_edit(Region Gain)"]);
    m.strip_mouse_up_in(PANE, &mut p, &fr, at(band.x, -17.), Modifiers::NONE);
    // A second click does nothing a first did not: it selects, no edit.
    f.clear_calls();
    let (mut m, f) = {
        let (f, m) = song();
        (m, f)
    };
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, band, 2, Modifiers::NONE);
    m.strip_mouse_up_in(PANE, &mut p, &fr, band, Modifiers::NONE);
    assert_eq!(m.selection().events, [8]);
    assert!(begins(&f).is_empty());
    assert!(!f.calls().iter().any(|c| c.starts_with("begin_edit")));
}
