//! Swift `RegionStripTests`: the strip's lines, rects, hits and move.

mod support;

use std::collections::HashMap;

use vizdaw_app::arrangement::{Point, Rect, TimeAxis};
use vizdaw_app::editor::Snap;
use vizdaw_app::piano_roll::{
    RegionHit, RegionItem, RegionLane, RegionLine, SIDE, height, hit, lines, move_command,
    strip_label, title_covered,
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
