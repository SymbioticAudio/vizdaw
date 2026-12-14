//! The tempo lane under the arrange window's ruler, the model (Task 12,
//! Ruling P2): shown from the layout, its vertical range, and the lane
//! tools on the tempo map. Every edit is one `SetTempo` with the whole map.

mod support;

use std::sync::Arc;

use support::{FakeSession, four_four, roll_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{
    ArrangementFrame, ArrangementHit, Geometry, LanePress, Modifiers, Point, TEMPO_LANE_HEIGHT,
    TimeAxis, tempo_range,
};
use vizdaw_app::automation_lane::{LaneHit, LaneView};
use vizdaw_app::editor::Tool;
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::events::{SegmentShapeRow as S, SequenceInfo, TempoPointRow};

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const NONE: Modifiers = Modifiers::NONE;

fn pt(tick: i64, bpm: f64, shape: S) -> TempoPointRow {
    TempoPointRow { tick, bpm, shape }
}

/// Song 3 with tempo map `tempo`, a model on it, snap off and the calls
/// so far cleared.
fn with_tempo(tempo: Vec<TempoPointRow>) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(roll_fake());
    f.set_info(
        3,
        SequenceInfo {
            tempo,
            ..four_four(3)
        },
    );
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| l.snap.enabled = false);
    f.clear_calls();
    (f, m)
}

/// A lane 100 points tall at the top, from 100 to 150 BPM, 384 ticks a
/// point: y 60 is 120 BPM, y 40 is 130.
fn view() -> LaneView {
    LaneView {
        axis: TimeAxis::new(384., 0),
        top: 0.,
        height: 100.,
        min: 100.,
        max: 150.,
    }
}

fn press(hit: LaneHit, from: (f32, f32), tool: Tool, modifiers: Modifiers) -> LanePress {
    LanePress {
        hit,
        from,
        tool,
        modifiers,
    }
}

fn edit_calls(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c == "edit" || c.starts_with("edit_all") || c.starts_with("begin_edit"))
        .collect()
}

/// The last tempo map sent.
fn sent(f: &FakeSession) -> Vec<TempoPointRow> {
    match f.edits().last() {
        Some(EditCommand::Sequence {
            edit: SequenceEdit::SetTempo { seq: 3, tempo },
        }) => tempo.clone(),
        other => panic!("expected a SetTempo, got {other:?}"),
    }
}

#[test]
fn show_and_hide_from_layout() {
    let (f, mut m) = with_tempo(vec![pt(0, 120., S::Hold)]);
    assert!(!m.tempo_lane_shown(), "hidden at first");
    m.set_tempo_lane_shown(true);
    assert!(m.tempo_lane_shown());
    m.save_as(std::path::Path::new("/tmp/x/a.vizdaw")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&f.layout().unwrap()).unwrap();
    assert_eq!(written["tempoLane"], serde_json::json!(true));
    let reopened = DocumentModel::new(f.clone()).unwrap();
    assert!(reopened.tempo_lane_shown(), "it comes back from ui.json");

    m.set_tempo_lane_shown(false);
    m.save_as(std::path::Path::new("/tmp/x/a.vizdaw")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&f.layout().unwrap()).unwrap();
    assert!(written.get("tempoLane").is_none(), "hidden: the key goes");
    assert!(!DocumentModel::new(f.clone()).unwrap().tempo_lane_shown());
}

#[test]
fn range_has_margin() {
    let (_, m) = with_tempo(vec![pt(0, 100., S::Straight), pt(BAR, 140., S::Hold)]);
    assert_eq!(m.tempo_lane_range(3), (96., 144.));
    let (_, m) = with_tempo(vec![pt(0, 120., S::Hold)]);
    assert_eq!(
        m.tempo_lane_range(3),
        (115., 125.),
        "at least 10 BPM, centred"
    );
    // Kept inside 5 to 999.
    assert_eq!(tempo_range(&[pt(0, 5., S::Hold)]), (5., 15.));
    assert_eq!(tempo_range(&[pt(0, 999., S::Hold)]), (989., 999.));
    assert_eq!(
        tempo_range(&[pt(0, 5., S::Hold), pt(BAR, 999., S::Hold)]),
        (5., 999.)
    );
    // An empty map reads as 120 BPM.
    assert_eq!(tempo_range(&[]), (115., 125.));
}

#[test]
fn pencil_adds_tempo_point_one_undo_step() {
    let curve = S::EaseIn { bend: 700 };
    let (f, mut m) = with_tempo(vec![pt(0, 120., curve), pt(BAR, 140., S::Hold)]);
    let hit = LaneHit::Empty {
        tick: Q,
        value: 130.,
    };
    assert!(m.tempo_click(3, hit, Tool::Pencil));
    assert_eq!(edit_calls(&f), ["edit"], "one undo step");
    assert_eq!(
        sent(&f),
        vec![
            pt(0, 120., curve),
            pt(Q, 130., curve),
            pt(BAR, 140., S::Hold)
        ],
        "the whole map, the new point copying its segment's shape"
    );
    // After the last point the new one holds.
    let after = LaneHit::Empty {
        tick: 2 * BAR,
        value: 100.,
    };
    assert!(m.tempo_click(3, after, Tool::Pencil));
    assert_eq!(sent(&f).last(), Some(&pt(2 * BAR, 100., S::Hold)));
    // The Pencil on a point adds nothing; the Eraser deletes one.
    assert!(!m.tempo_click(3, LaneHit::Point(1), Tool::Pencil));
    assert!(m.tempo_click(3, LaneHit::Point(1), Tool::Eraser));
    let tempo = sent(&f);
    assert_eq!(tempo.len(), 3, "{tempo:?}");
    assert!(tempo.iter().all(|p| p.tick != Q));
}

#[test]
fn first_point_stays_at_zero() {
    let (f, mut m) = with_tempo(vec![pt(0, 120., S::Hold), pt(BAR, 140., S::Hold)]);
    let p = press(LaneHit::Point(0), (0., 60.), Tool::Arrow, NONE);
    m.tempo_drag(3, p, (20., 50.), &view());
    m.tempo_drag(3, p, (40., 40.), &view());
    assert_eq!(m.tempo_lane_points(3)[0].tick, 0, "previewed on tick 0");
    assert!(edit_calls(&f).is_empty(), "nothing sent while dragging");
    assert!(m.tempo_release((40., 40.), &view()));
    assert_eq!(edit_calls(&f), ["edit"]);
    assert_eq!(
        sent(&f),
        vec![pt(0, 130., S::Hold), pt(BAR, 140., S::Hold)],
        "still on tick 0, its BPM changed"
    );

    // The Eraser on it, by click or by sweep, changes nothing.
    let (f, mut m) = with_tempo(vec![pt(0, 120., S::Hold), pt(BAR, 140., S::Hold)]);
    assert!(!m.tempo_click(3, LaneHit::Point(0), Tool::Eraser));
    let p = press(LaneHit::Point(0), (0., 60.), Tool::Eraser, NONE);
    m.tempo_drag(3, p, (20., 60.), &view());
    assert!(!m.tempo_release((20., 60.), &view()));
    assert!(edit_calls(&f).is_empty(), "the map is unchanged");
    // A sweep over both erases only the second.
    let p = press(LaneHit::Point(0), (0., 60.), Tool::Eraser, NONE);
    m.tempo_drag(3, p, (200., 60.), &view());
    assert!(m.tempo_release((200., 60.), &view()));
    assert_eq!(sent(&f), vec![pt(0, 120., S::Hold)]);
}

#[test]
fn drag_onto_neighbour_stops_short() {
    let tempo = vec![
        pt(0, 120., S::Hold),
        pt(BAR, 120., S::Hold),
        pt(2 * BAR, 120., S::Hold),
    ];
    // Bar 2 is at x 160; bar 3 at 320. Right, past bar 3.
    let (f, mut m) = with_tempo(tempo.clone());
    let p = press(LaneHit::Point(1), (160., 60.), Tool::Arrow, NONE);
    m.tempo_drag(3, p, (400., 60.), &view());
    assert!(m.tempo_release((400., 60.), &view()));
    assert_eq!(
        sent(&f).iter().map(|p| p.tick).collect::<Vec<_>>(),
        [0, 2 * BAR - 1, 2 * BAR]
    );
    // Left, past the first point.
    let (f, mut m) = with_tempo(tempo);
    let p = press(LaneHit::Point(1), (160., 60.), Tool::Arrow, NONE);
    m.tempo_drag(3, p, (-50., 60.), &view());
    assert!(m.tempo_release((-50., 60.), &view()));
    assert_eq!(
        sent(&f).iter().map(|p| p.tick).collect::<Vec<_>>(),
        [0, 1, 2 * BAR]
    );
}

#[test]
fn option_drag_bends_tempo_segment() {
    let (f, mut m) = with_tempo(vec![pt(0, 110., S::Straight), pt(BAR, 140., S::Hold)]);
    let p = press(
        LaneHit::Segment(0),
        (80., 50.),
        Tool::Arrow,
        Modifiers::OPTION,
    );
    m.tempo_drag(3, p, (80., 40.), &view());
    m.tempo_drag(3, p, (80., 30.), &view());
    assert_eq!(
        m.tempo_lane_points(3)[0].shape,
        S::EaseOut { bend: 400 },
        "up 20 of a 100-point lane eases out, previewed"
    );
    assert!(edit_calls(&f).is_empty());
    assert!(m.tempo_release((80., 30.), &view()));
    assert_eq!(edit_calls(&f), ["edit"], "one undo step");
    assert_eq!(
        sent(&f),
        vec![
            pt(0, 110., S::EaseOut { bend: 400 }),
            pt(BAR, 140., S::Hold)
        ]
    );
    // A plain drag moves both ends.
    let p = press(LaneHit::Segment(0), (80., 50.), Tool::Arrow, NONE);
    m.tempo_drag(3, p, (80., 60.), &view());
    assert!(m.tempo_release((80., 60.), &view()));
    let bpms: Vec<f64> = sent(&f).iter().map(|p| p.bpm).collect();
    assert_eq!(bpms, [105., 135.]);
    // The shape menu and a shape set from it.
    let menu = m.tempo_shape_menu(3, Q).unwrap();
    assert!(menu.enabled);
    assert!(m.tempo_shape_menu(3, 2 * BAR).is_none(), "after the last");
    assert!(m.tempo_set_shape(3, Q, S::SCurve { bend: 500 }));
    assert_eq!(sent(&f)[0].shape, S::SCurve { bend: 500 });
}

#[test]
fn rows_shift_down_when_shown() {
    let (_, mut m) = with_tempo(vec![pt(0, 120., S::Hold), pt(BAR, 140., S::Hold)]);
    let geometry = |m: &DocumentModel| Geometry {
        top_band: m.arrange_top_band(),
        ..Geometry::default()
    };
    let hidden = geometry(&m);
    m.set_tempo_lane_shown(true);
    let shown = geometry(&m);
    assert_eq!(shown.row_top(0), hidden.row_top(0) + TEMPO_LANE_HEIGHT);
    assert_eq!(TEMPO_LANE_HEIGHT, 64.);
    assert_eq!(shown.row_at(10., 3), None, "the band is no track's row");
    assert_eq!(shown.row_at(64., 3), Some(0));
    assert_eq!(
        shown.content_height(3),
        hidden.content_height(3) + TEMPO_LANE_HEIGHT
    );
    // A press in the band goes to the tempo lane, never to a track.
    let frame = ArrangementFrame {
        geometry: shown,
        axis: TimeAxis::new(384., 0),
    };
    let hit = m.arrange_hit(&frame, Point { x: 300., y: 10. });
    assert!(matches!(hit, ArrangementHit::Tempo { .. }), "{hit:?}");
    // The first point at x 0, 120 BPM: the view runs 116 to 144 inside
    // the band's insets (4 to 60).
    let view = m.tempo_lane_view(&frame, 3);
    assert_eq!((view.top, view.height), (4., 56.));
    let y = view.y(120.);
    assert_eq!(
        m.arrange_hit(&frame, Point { x: 0., y }),
        ArrangementHit::Tempo {
            hit: LaneHit::Point(0)
        }
    );
    // Hidden: the same point is a track row.
    m.set_tempo_lane_shown(false);
    let frame = ArrangementFrame {
        geometry: geometry(&m),
        axis: TimeAxis::new(384., 0),
    };
    assert!(!matches!(
        m.arrange_hit(&frame, Point { x: 300., y: 10. }),
        ArrangementHit::Tempo { .. }
    ));
}
