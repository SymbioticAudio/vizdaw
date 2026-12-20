//! Swift `ListRowsTests`: row order, ranges and filters, columns, cell
//! text of every kind, and a long list.

mod support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use support::four_four;
use vizdaw_app::list::{
    Bend14, ListChange, ListColumn, ListColumns, ListContext, ListEdit, ListFilter, ListInput,
    ListKind, ListLane, ListRow, ListSource, ListText, Value7, Velocity7, build_rows,
    per_note_title,
};
use vizdaw_ffi::edit::{LaneRef, ViewFilterRow};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow, EventKindRow, EventRow, MarkerRow, MeterEntryRow,
    PerNoteKindRow, PerNotePoint, SegmentShapeRow, TempoPointRow, TextKindRow,
};

const Q: i64 = 15_360;
const LANE_A: LaneRef = LaneRef { seq: 3, lane: 31 };
const LANE_B: LaneRef = LaneRef { seq: 3, lane: 32 };

fn ev(id: u64, tick: i64, kind: EventKindRow) -> EventRow {
    EventRow::blank(id, tick, kind)
}

fn context() -> ListContext {
    let mut info = four_four(3);
    info.tempo.push(TempoPointRow {
        tick: 16 * Q,
        bpm: 90.,
        shape: vizdaw_ffi::events::SegmentShapeRow::Straight,
    });
    info.markers = vec![MarkerRow {
        tick: Q,
        name: "Verse".into(),
    }];
    let mut c = ListContext::new(3);
    c.meter = info.meter.clone();
    c.info = Some(info);
    c.lane_names = [(LANE_A, "Chords".into()), (LANE_B, "Bass".into())].into();
    c.dest_names = [(5, "Piano".into()), (6, "Bass Synth".into())].into();
    c.seq_names = [(2, "Groove".into())].into();
    c
}

fn lane(key: LaneRef, events: Vec<EventRow>, dest: u64) -> ListLane {
    ListLane {
        key,
        events: events.into(),
        dest: Some(dest),
    }
}

fn ids(rows: &[ListRow]) -> Vec<&str> {
    rows.iter().map(ListRow::id).collect()
}

fn dests(d: &[u64]) -> Option<BTreeSet<u64>> {
    Some(d.iter().copied().collect())
}

#[test]
fn rows_are_sorted_with_map_rows_first() {
    let a = lane(
        LANE_A,
        vec![ev(6, 0, EventKindRow::Cc), ev(5, Q, EventKindRow::Note)],
        5,
    );
    let b = lane(LANE_B, vec![ev(7, 0, EventKindRow::Note)], 6);
    let input = ListInput {
        lanes: vec![a, b],
        range: None,
        info: context().info,
    };
    let rows = build_rows(&input, &ListFilter::default());
    assert_eq!(ids(&rows), ["t0", "m0", "e6", "e7", "k0", "e5", "t1"]);
    assert!(rows[2].lane() == Some(LANE_A) && rows[3].lane() == Some(LANE_B));
}

#[test]
fn block_ranges_and_filters_leave_rows_out() {
    let text = EventRow {
        text: Some("hi".into()),
        text_kind: Some(TextKindRow::Lyric),
        ..ev(8, 0, EventKindRow::Text)
    };
    let a = lane(
        LANE_A,
        vec![
            ev(6, 0, EventKindRow::Cc),
            ev(5, Q, EventKindRow::Note),
            text,
        ],
        5,
    );
    let b = lane(LANE_B, vec![ev(7, 0, EventKindRow::Note)], 6);
    let only = |lanes: Vec<ListLane>, range, filter: ListFilter| {
        build_rows(
            &ListInput {
                lanes,
                range,
                info: None,
            },
            &filter,
        )
    };
    let in_block = only(vec![a.clone()], Some(0..Q), ListFilter::default());
    assert_eq!(
        ids(&in_block),
        ["e6", "e8"],
        "the note at q starts after the block"
    );
    let no_cc = only(
        vec![a.clone(), b.clone()],
        None,
        ListFilter::new([ListKind::Cc], None),
    );
    assert!(!ids(&no_cc).contains(&"e6"));
    let piano = only(vec![a, b], None, ListFilter::new([], dests(&[5])));
    assert_eq!(
        ids(&piano),
        ["e6", "e8", "e5"],
        "Bass's note is hidden; text ignores destinations"
    );
    let routed = EventRow {
        dest: Some(6),
        ..ev(9, 0, EventKindRow::Note)
    };
    let own = only(
        vec![lane(LANE_A, vec![routed], 5)],
        None,
        ListFilter::new([], dests(&[5])),
    );
    assert!(
        own.is_empty(),
        "an event's own destination wins over its lane's"
    );
    assert_eq!(
        ListFilter::new([ListKind::Cc, ListKind::Tempo], None).view_filter(),
        Some(ViewFilterRow {
            hidden_kinds: vec![EventKindRow::Cc],
            hidden_lanes: vec![]
        })
    );
    assert_eq!(ListFilter::default().view_filter(), None);
}

#[test]
fn optional_columns_and_the_lane_column() {
    use ListColumn::*;
    assert_eq!(
        ListColumns::default().visible(1),
        [Position, Duration, Kind, Dest, Data1, Data2, Shape, Mute]
    );
    let all = ListColumns {
        end: true,
        release: true,
        smpte: true,
        ..ListColumns::default()
    };
    assert_eq!(
        all.visible(2),
        [
            Position, End, Duration, Kind, Lane, Dest, Data1, Data2, Shape, Release, Smpte, Mute
        ]
    );
    let titles: Vec<_> = ListColumn::ALL.iter().map(|c| c.title()).collect();
    assert_eq!(
        titles,
        [
            "Position",
            "End",
            "Length",
            "Kind",
            "Track",
            "Destination",
            "Data 1",
            "Data 2",
            "Shape",
            "Release",
            "SMPTE",
            "Mute"
        ]
    );
    let kinds: Vec<_> = ListKind::ALL.iter().map(|k| k.title()).collect();
    assert_eq!(
        kinds,
        [
            "Note",
            "Per-Note",
            "Controller",
            "Pitch Bend",
            "Channel Pressure",
            "Poly Pressure",
            "Program",
            "SysEx",
            "Text",
            "Reference",
            "Audio Region",
            "Tempo",
            "Meter and Key",
            "Marker",
            "Automation"
        ]
    );
}

#[test]
fn cells_show_every_kind() {
    let c = context();
    let row = |e: &EventRow| ListRow::event_row(LANE_A, e.clone());
    let cells = |e: &EventRow| {
        let r = row(e);
        [ListColumn::Kind, ListColumn::Data1, ListColumn::Data2]
            .map(|col| ListText::cell(&r, col, &c))
    };
    let note = EventRow {
        pitch: 60,
        velocity: Velocity7::up(100),
        duration: Q + Q / 4,
        ..ev(1, Q, EventKindRow::Note)
    };
    let nr = row(&note);
    assert_eq!(cells(&note), ["Note", "C4", "100"]);
    assert_eq!(ListText::cell(&nr, ListColumn::Position, &c), "1.2.0");
    assert_eq!(ListText::cell(&nr, ListColumn::Duration, &c), "1.240");
    assert_eq!(ListText::cell(&nr, ListColumn::End, &c), "1.3.240");
    assert_eq!(ListText::cell(&nr, ListColumn::Dest, &c), "Track");
    assert_eq!(ListText::cell(&nr, ListColumn::Lane, &c), "Chords");
    assert_eq!(
        ListText::summary(&nr, &c),
        "Note C4, bar 1 beat 2, velocity 100"
    );
    let cc = EventRow {
        value2: 7,
        value: i64::from(Value7::up(64)),
        dest: Some(6),
        ..ev(2, 0, EventKindRow::Cc)
    };
    assert_eq!(cells(&cc), ["Controller", "7", "64"]);
    assert_eq!(
        ListText::cell(&row(&cc), ListColumn::Dest, &c),
        "Bass Synth"
    );
    let pb = EventRow {
        value: i64::from(Bend14::up(-100)),
        ..ev(3, 0, EventKindRow::PitchBend)
    };
    assert_eq!(cells(&pb), ["Pitch Bend", "", "-100"]);
    let program = EventRow {
        value: 9,
        value2: 5,
        ..ev(4, 0, EventKindRow::Program)
    };
    assert_eq!(cells(&program), ["Program", "9", "0:5"]);
    let sysex = EventRow {
        data: vec![0x7E, 0x7F, 0x09, 0x01],
        ..ev(5, 0, EventKindRow::SysEx)
    };
    assert_eq!(cells(&sysex), ["SysEx", "4 bytes", "7E 7F 09 01"]);
    let text = EventRow {
        text: Some("verse".into()),
        text_kind: Some(TextKindRow::Lyric),
        ..ev(6, 0, EventKindRow::Text)
    };
    assert_eq!(cells(&text), ["Lyric", "Lyric", "verse"]);
    let mut reference = EventRow {
        ref_seq: Some(2),
        ref_loops: 3,
        ref_transpose: 2,
        ..ev(7, 0, EventKindRow::Reference)
    };
    assert_eq!(cells(&reference), ["Reference", "Groove", "\u{d7}3 +2"]);
    reference.ref_loops = 0;
    reference.ref_transpose = -1;
    assert_eq!(cells(&reference)[2], "fill -1");
    let region = EventRow {
        gain_db: -3.5,
        ..ev(8, 0, EventKindRow::AudioRegion)
    };
    assert_eq!(cells(&region), ["Audio Region", "Audio", "-3.5 dB"]);
    let info = c.info.clone().unwrap();
    let tempo = ListRow::new(ListSource::Tempo {
        index: 1,
        point: info.tempo[1],
    });
    assert_eq!(
        [ListColumn::Data1, ListColumn::Data2].map(|col| ListText::cell(&tempo, col, &c)),
        ["90.00", "ramp"]
    );
    let meter = ListRow::new(ListSource::Meter {
        index: 0,
        entry: MeterEntryRow {
            tick: 0,
            num: 6,
            den: 8,
            sharps: 2,
            minor: false,
        },
    });
    assert_eq!(
        [ListColumn::Data1, ListColumn::Data2].map(|col| ListText::cell(&meter, col, &c)),
        ["6/8", "D major"]
    );
    let marker = ListRow::new(ListSource::Marker {
        index: 0,
        marker: info.markers[0].clone(),
    });
    assert_eq!(ListText::cell(&marker, ListColumn::Data2, &c), "Verse");
    assert!(
        !ListText::editable(&tempo, ListColumn::Kind)
            && ListText::editable(&tempo, ListColumn::Position)
    );
    let first = ListRow::new(ListSource::Tempo {
        index: 0,
        point: info.tempo[0],
    });
    assert!(
        !ListText::editable(&first, ListColumn::Position),
        "the first tempo stays at 0"
    );
    assert!(!ListText::editable(&row(&sysex), ListColumn::Data2));
    // References and regions are shown, not edited, here.
    for e in [&reference, &region] {
        for col in ListColumn::ALL {
            assert!(!ListText::editable(&row(e), col), "{:?} {col:?}", e.kind);
        }
    }
    // An automation point takes its position, mute and value (Swift
    // `ListRows.swift:399-420`).
    let automation = ev(9, 0, EventKindRow::Automation);
    for col in ListColumn::ALL {
        let want = matches!(
            col,
            ListColumn::Position | ListColumn::Smpte | ListColumn::Mute | ListColumn::Data2
        );
        assert_eq!(ListText::editable(&row(&automation), col), want, "{col:?}");
    }
}

#[test]
fn building_rows_for_a_hundred_thousand_events_is_quick() {
    let events: Vec<EventRow> = (0..100_000)
        .map(|i| ev(i, i as i64 * 240, EventKindRow::Note))
        .collect();
    let input = ListInput {
        lanes: vec![lane(LANE_A, events, 5)],
        range: None,
        info: None,
    };
    let start = Instant::now();
    let rows = build_rows(&input, &ListFilter::default());
    assert_eq!(rows.len(), 100_000);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "debug build bound: {:?}",
        start.elapsed()
    );
}

#[test]
fn full_resolution_cells() {
    use vizdaw_app::list::ValueResolution;
    let mut c = context();
    c.values = ValueResolution::Full;
    let row = |e: EventRow| ListRow::event_row(LANE_A, e);
    let cell = |r: &ListRow, col| ListText::cell(r, col, &c);
    let note = row(EventRow {
        pitch: 60,
        velocity: 0x8123,
        release_velocity: 0x4000,
        ..ev(1, 0, EventKindRow::Note)
    });
    assert_eq!(cell(&note, ListColumn::Data2), "33059");
    assert_eq!(cell(&note, ListColumn::Release), "16384");
    assert_eq!(
        ListText::summary(&note, &c),
        "Note C4, bar 1 beat 1, velocity 33059"
    );
    let cc = row(EventRow {
        value2: 7,
        value: i64::from(u32::MAX),
        ..ev(2, 0, EventKindRow::Cc)
    });
    assert_eq!(cell(&cc, ListColumn::Data1), "7");
    assert_eq!(cell(&cc, ListColumn::Data2), "4294967295");
    let bend = |v: i64| {
        row(EventRow {
            value: v,
            ..ev(3, 0, EventKindRow::PitchBend)
        })
    };
    assert_eq!(cell(&bend(0x8000_0000), ListColumn::Data2), "0");
    assert_eq!(cell(&bend(0), ListColumn::Data2), "-2147483648");
    let prog = row(EventRow {
        value: 5,
        value2: 130,
        ..ev(4, 0, EventKindRow::Program)
    });
    assert_eq!(cell(&prog, ListColumn::Data1), "5");
    assert_eq!(cell(&prog, ListColumn::Data2), "1:2");
}

fn point(kind: PerNoteKindRow, offset: i64, value: u32) -> PerNotePoint {
    PerNotePoint {
        kind,
        offset,
        value,
    }
}

/// Notes 1 at 0 and 2 at q; note 1 holds Registered 74 at q/2, a bend at
/// 0 and Assignable 3 at q/2.
fn per_note_lane() -> ListLane {
    let one = EventRow {
        pitch: 60,
        duration: 2 * Q,
        velocity: Velocity7::up(100),
        per_note: vec![
            point(
                PerNoteKindRow::Registered { index: 74 },
                Q / 2,
                Value7::up(100),
            ),
            point(PerNoteKindRow::PitchBend, 0, 0x8000_0000),
            point(PerNoteKindRow::Assignable { index: 3 }, Q / 2, 7),
        ],
        ..ev(1, 0, EventKindRow::Note)
    };
    let two = EventRow {
        pitch: 62,
        duration: Q,
        ..ev(2, Q, EventKindRow::Note)
    };
    lane(LANE_A, vec![one, two], 5)
}

fn per_note_rows(range: Option<std::ops::Range<i64>>, filter: &ListFilter) -> Vec<ListRow> {
    build_rows(
        &ListInput {
            lanes: vec![per_note_lane()],
            range,
            info: None,
        },
        filter,
    )
}

#[test]
fn per_note_rows_follow_their_note() {
    use vizdaw_app::list::ValueResolution;
    let rows = per_note_rows(None, &ListFilter::default());
    assert_eq!(ids(&rows), ["e1", "p1.1", "p1.0", "p1.2", "e2"]);
    let points = &rows[1..4];
    let mut c = context();
    let cell = |r: &ListRow, col, c: &ListContext| ListText::cell(r, col, c);
    assert_eq!(
        points
            .iter()
            .map(|r| cell(r, ListColumn::Kind, &c))
            .collect::<Vec<_>>(),
        [
            "Per-Note Pitch Bend",
            "Per-Note Registered",
            "Per-Note Assignable"
        ]
    );
    assert_eq!(
        points
            .iter()
            .map(|r| cell(r, ListColumn::Data1, &c))
            .collect::<Vec<_>>(),
        ["", "74", "3"]
    );
    assert_eq!(cell(&points[0], ListColumn::Data2, &c), "0");
    assert_eq!(cell(&points[1], ListColumn::Data2, &c), "100");
    assert_eq!(cell(&points[0], ListColumn::Position, &c), "1.1.0");
    assert_eq!(cell(&points[1], ListColumn::Position, &c), "1.1.480");
    assert_eq!(points[1].tick(), Q / 2);
    for r in points {
        assert_eq!(r.kind(), ListKind::PerNote);
        assert_eq!(r.lane(), Some(LANE_A));
        assert!(r.event().is_none() && r.is_child());
        assert_eq!(r.note().map(|n| n.id), Some(1));
        assert_eq!(cell(r, ListColumn::Lane, &c), "Chords");
        for col in [
            ListColumn::Dest,
            ListColumn::End,
            ListColumn::Duration,
            ListColumn::Release,
            ListColumn::Mute,
        ] {
            assert_eq!(cell(r, col, &c), "", "{} {col:?}", r.id());
        }
    }
    assert!(!rows[0].is_child() && rows[0].note().map(|n| n.id) == Some(1));
    let (note, p) = points[1].per_note().unwrap();
    assert_eq!(
        (note.id, p.kind),
        (1, PerNoteKindRow::Registered { index: 74 })
    );
    assert!(rows[0].per_note().is_none());
    assert_eq!(
        ListText::summary(&points[1], &c),
        "Per-Note Registered, bar 1 beat 1, 74, 100"
    );
    c.values = ValueResolution::Full;
    assert_eq!(cell(&points[0], ListColumn::Data2, &c), "0");
    assert_eq!(
        cell(&points[1], ListColumn::Data2, &c),
        Value7::up(100).to_string()
    );
    assert_eq!(
        per_note_title(PerNoteKindRow::PitchBend),
        "Per-Note Pitch Bend"
    );
}

#[test]
fn per_note_rows_obey_the_filter() {
    let no_points = per_note_rows(None, &ListFilter::new([ListKind::PerNote], None));
    assert_eq!(ids(&no_points), ["e1", "e2"]);
    let no_notes = per_note_rows(None, &ListFilter::new([ListKind::Note], None));
    assert!(no_notes.is_empty(), "{:?}", ids(&no_notes));
    let other_dest = per_note_rows(None, &ListFilter::new([], dests(&[6])));
    assert!(other_dest.is_empty(), "{:?}", ids(&other_dest));
    let block = per_note_rows(Some(1..Q), &ListFilter::default());
    assert!(
        block.is_empty(),
        "the note starts before the block: {:?}",
        ids(&block)
    );
    let f = ListFilter::new([ListKind::PerNote], None);
    let json = serde_json::to_string(&f).unwrap();
    assert!(json.contains("\"perNote\""), "{json}");
    assert_eq!(serde_json::from_str::<ListFilter>(&json).unwrap(), f);
    assert_eq!(ListKind::PerNote.name(), "perNote");
    assert_eq!(ListKind::PerNote.title(), "Per-Note");
    assert_eq!(ListKind::PerNote.event_kind(), None);
    assert!(ListKind::PerNote.is_midi());
    assert_eq!(ListKind::ALL[1], ListKind::PerNote);
    assert!(ListKind::INSERTABLE.contains(&ListKind::PerNote));
}

#[test]
fn per_note_rows_are_editable_where_the_spec_says() {
    let rows = per_note_rows(None, &ListFilter::default());
    for r in &rows[1..4] {
        // Data 1 on a bend too: typing a number makes it Registered.
        for col in ListColumn::ALL {
            let want = matches!(
                col,
                ListColumn::Position | ListColumn::Data1 | ListColumn::Data2
            );
            assert_eq!(ListText::editable(r, col), want, "{} {col:?}", r.id());
        }
    }
}

#[test]
fn a_note_with_two_thousand_points_builds_quickly() {
    let events: Vec<EventRow> = (0..200)
        .map(|i| EventRow {
            duration: 4 * Q,
            per_note: (0..2_000)
                .map(|o| point(PerNoteKindRow::PitchBend, o, 0x8000_0000))
                .collect(),
            ..ev(i, i as i64 * 4 * Q, EventKindRow::Note)
        })
        .collect();
    let input = ListInput {
        lanes: vec![lane(LANE_A, events, 5)],
        range: None,
        info: None,
    };
    let start = Instant::now();
    let rows = build_rows(&input, &ListFilter::default());
    let took = start.elapsed();
    assert_eq!(rows.len(), 200 * 2_001);
    assert!(took < Duration::from_secs(1), "debug build bound: {took:?}");
    let arc = |r: &ListRow| match &r.source {
        ListSource::PerNote { note, .. } => note.clone(),
        _ => panic!("{} is not a per-note row", r.id()),
    };
    let first = arc(&rows[1]);
    for r in &rows[2..2_001] {
        assert!(Arc::ptr_eq(&first, &arc(r)), "{}", r.id());
    }
    assert_eq!(rows[2_001].id(), "e1");
}

#[test]
fn an_old_filter_without_per_note_shows_per_note_rows() {
    let old: ListFilter = serde_json::from_str(r#"{"hiddenKinds":["cc","tempo"]}"#).unwrap();
    assert!(!old.hidden_kinds.contains(&ListKind::PerNote));
    let rows = per_note_rows(None, &old);
    assert_eq!(ids(&rows), ["e1", "p1.1", "p1.0", "p1.2", "e2"]);
    let none: ListFilter = serde_json::from_str("{}").unwrap();
    assert_eq!(ids(&per_note_rows(None, &none)).len(), 5);
}

fn auto_point(target: AutomationTargetRow, shape: SegmentShapeRow) -> ListRow {
    ListRow::event_row(
        LANE_A,
        EventRow {
            automation: Some(AutomationRow {
                target,
                value: 0.5,
                shape,
            }),
            ..ev(9, 0, EventKindRow::Automation)
        },
    )
}

#[test]
fn shape_column_shows_and_edits() {
    let c = context();
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    let shown = |s| ListText::cell(&auto_point(fader, s), ListColumn::Shape, &c);
    assert_eq!(shown(SegmentShapeRow::Straight), "straight");
    assert_eq!(shown(SegmentShapeRow::Hold), "hold");
    assert_eq!(shown(SegmentShapeRow::EaseIn { bend: 500 }), "ease in 500");
    assert_eq!(
        shown(SegmentShapeRow::EaseOut { bend: 750 }),
        "ease out 750"
    );
    assert_eq!(shown(SegmentShapeRow::SCurve { bend: 500 }), "s-curve 500");

    let row = auto_point(fader, SegmentShapeRow::Straight);
    assert!(ListText::editable(&row, ListColumn::Shape));
    let change = ListEdit::commit("ease out 750", ListColumn::Shape, &row, &c).unwrap();
    assert_eq!(
        change,
        ListChange::Edit(
            vizdaw_ffi::edit::EditCommand::Event {
                edit: vizdaw_ffi::edit::EventEdit::SetShape {
                    events: vec![9],
                    shape: SegmentShapeRow::EaseOut { bend: 750 },
                },
            },
            0
        )
    );
    // The bend is optional.
    let change = ListEdit::commit("S-Curve", ListColumn::Shape, &row, &c).unwrap();
    assert!(matches!(
        change,
        ListChange::Edit(
            vizdaw_ffi::edit::EditCommand::Event {
                edit: vizdaw_ffi::edit::EventEdit::SetShape {
                    shape: SegmentShapeRow::SCurve { bend: 500 },
                    ..
                }
            },
            _
        )
    ));
    assert!(ListEdit::commit("ease in 5000", ListColumn::Shape, &row, &c).is_err());
    assert!(ListEdit::commit("wobbly", ListColumn::Shape, &row, &c).is_err());
    assert_eq!(
        ListEdit::commit("straight", ListColumn::Shape, &row, &c).unwrap(),
        ListChange::Unchanged
    );

    // A mute row takes no curve; a stepped parameter is refused on commit.
    let mute = auto_point(
        AutomationTargetRow::StripMute { strip: 1 },
        SegmentShapeRow::Hold,
    );
    assert!(!ListText::editable(&mute, ListColumn::Shape));
    let param = AutomationTargetRow::PluginParam { slot: 2, param: 3 };
    let mut stepped = context();
    stepped.stepped_targets.insert(param);
    let row = auto_point(param, SegmentShapeRow::Hold);
    assert!(ListEdit::commit("straight", ListColumn::Shape, &row, &stepped).is_err());
    assert!(ListEdit::commit("straight", ListColumn::Shape, &row, &c).is_ok());

    // Other rows show nothing there and are not editable.
    let note_row = || ListRow::event_row(LANE_A, ev(1, 0, EventKindRow::Note));
    assert_eq!(ListText::cell(&note_row(), ListColumn::Shape, &c), "");
    assert!(!ListText::editable(&note_row(), ListColumn::Shape));
}

#[test]
fn tempo_rows_show_ramp_jump_or_the_curve() {
    let c = context();
    let info = c.info.clone().unwrap();
    let at = |shape| {
        ListRow::new(ListSource::Tempo {
            index: 1,
            point: TempoPointRow {
                shape,
                ..info.tempo[1]
            },
        })
    };
    let cells = |shape| {
        let r = at(shape);
        (
            ListText::cell(&r, ListColumn::Data2, &c),
            ListText::cell(&r, ListColumn::Shape, &c),
        )
    };
    assert_eq!(
        cells(SegmentShapeRow::Straight),
        ("ramp".into(), "straight".into())
    );
    assert_eq!(cells(SegmentShapeRow::Hold), ("jump".into(), "hold".into()));
    assert_eq!(
        cells(SegmentShapeRow::EaseIn { bend: 500 }),
        ("ease in 500".into(), "ease in 500".into())
    );
    assert!(ListText::editable(
        &at(SegmentShapeRow::Hold),
        ListColumn::Shape
    ));
    // The Shape cell sends the whole map.
    let change = ListEdit::commit(
        "s-curve 300",
        ListColumn::Shape,
        &at(SegmentShapeRow::Hold),
        &c,
    )
    .unwrap();
    let ListChange::Edit(
        vizdaw_ffi::edit::EditCommand::Sequence {
            edit: vizdaw_ffi::edit::SequenceEdit::SetTempo { tempo, .. },
        },
        _,
    ) = change
    else {
        panic!("{change:?}");
    };
    assert_eq!(tempo.len(), info.tempo.len());
    assert_eq!(tempo[1].shape, SegmentShapeRow::SCurve { bend: 300 });
}

/// A MIDI region is the box around its events: the list shows its notes
/// (which name it as their owner) and never the region itself, under any
/// filter (slice midi-regions Task 8).
#[test]
fn the_list_does_not_show_region_rows() {
    let region = EventRow {
        duration: 4 * Q,
        region_name: Some("Verse".into()),
        ..ev(10, 0, EventKindRow::MidiRegion)
    };
    let note = EventRow {
        region: Some(10),
        pitch: 60,
        velocity: 0x8000,
        duration: Q,
        ..ev(11, Q, EventKindRow::Note)
    };
    let input = ListInput {
        lanes: vec![lane(LANE_A, vec![region, note], 5)],
        range: None,
        info: None,
    };
    for filter in [
        ListFilter::default(),
        serde_json::from_str::<ListFilter>("{}").unwrap(),
    ] {
        let rows = build_rows(&input, &filter);
        assert_eq!(ids(&rows), ["e11"]);
    }
    let ranged = ListInput {
        range: Some(0..2 * Q),
        ..input
    };
    assert_eq!(ids(&build_rows(&ranged, &ListFilter::default())), ["e11"]);
}
