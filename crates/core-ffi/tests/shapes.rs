//! Segment shapes across the FFI rows (automation points and tempo points).

use core_engine::fixtures::Builder;
use core_model::event::EventBody;
use core_model::shape::SegmentShape;
use vizdaw_ffi::events::{SegmentShapeRow, TempoPointRow, shape_of, spec};
use vizdaw_ffi::{
    AutomationRow, AutomationTargetRow, EditCommand, EventEdit, EventKindRow, EventRow,
    SequenceEdit, Session,
};

const TARGET: AutomationTargetRow = AutomationTargetRow::StripFader { strip: 1 };

fn point(tick: i64, value: f64, shape: SegmentShapeRow) -> EventRow {
    let mut r = EventRow::blank(0, tick, EventKindRow::Automation);
    r.automation = Some(AutomationRow {
        target: TARGET,
        value,
        shape,
    });
    r
}

fn lane() -> (std::sync::Arc<Session>, u64, u64) {
    let mut b = Builder::new();
    let (seq, lane) = b.sequence("S", "Auto", None).unwrap();
    (Session::from_document(b.finish()).unwrap(), seq.0, lane.0)
}

fn insert(s: &Session, seq: u64, lane: u64, rows: Vec<EventRow>) {
    s.edit(
        EditCommand::Event {
            edit: EventEdit::Insert {
                seq,
                lane,
                events: rows,
            },
        },
        None,
    )
    .unwrap();
}

#[test]
fn lane_events_report_shape() {
    let (s, seq, lane) = lane();
    let ease = SegmentShapeRow::EaseOut { bend: 750 };
    insert(&s, seq, lane, vec![point(0, 0.5, ease)]);
    let rows = s.lane_events(seq, lane).unwrap().events;
    assert_eq!(rows[0].automation.unwrap().shape, ease);
}

#[test]
fn insert_with_shape() {
    let (s, seq, lane) = lane();
    insert(
        &s,
        seq,
        lane,
        vec![point(0, 0.5, SegmentShapeRow::SCurve { bend: 500 })],
    );
    let rows = s.lane_events(seq, lane).unwrap().events;
    match spec(&rows[0]).unwrap().body {
        EventBody::Automation { shape, .. } => {
            assert_eq!(shape, SegmentShape::SCurve { bend: 500 });
        }
        b => panic!("{b:?}"),
    }
}

#[test]
fn set_shape_edit_and_undo() {
    let (s, seq, lane) = lane();
    insert(
        &s,
        seq,
        lane,
        vec![point(0, 0.5, SegmentShapeRow::Straight)],
    );
    let id = s.lane_events(seq, lane).unwrap().events[0].id;
    let shape_now = || {
        s.lane_events(seq, lane).unwrap().events[0]
            .automation
            .unwrap()
            .shape
    };
    s.edit(
        EditCommand::Event {
            edit: EventEdit::SetShape {
                events: vec![id],
                shape: SegmentShapeRow::Hold,
            },
        },
        None,
    )
    .unwrap();
    assert_eq!(shape_now(), SegmentShapeRow::Hold);
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Set Curve Shape")
    );
    s.undo().unwrap();
    assert_eq!(shape_now(), SegmentShapeRow::Straight);
}

#[test]
fn editing_the_value_through_the_row_path_keeps_the_shape() {
    let (s, seq, lane) = lane();
    let ease = SegmentShapeRow::EaseOut { bend: 750 };
    insert(&s, seq, lane, vec![point(0, 0.25, ease)]);
    let mut row = s.lane_events(seq, lane).unwrap().events[0].clone();
    row.automation.as_mut().unwrap().value = 0.75;
    assert_eq!(
        spec(&row).unwrap().body,
        EventBody::automation_shaped(
            core_model::automation::AutomationTarget::StripFader(core_model::ids::StripId(1)),
            0.75,
            shape_of(ease),
        )
    );
    s.edit(
        EditCommand::Event {
            edit: EventEdit::Replace { event: row.id, row },
        },
        None,
    )
    .unwrap();
    let a = s.lane_events(seq, lane).unwrap().events[0]
        .automation
        .unwrap();
    assert_eq!((a.value, a.shape), (0.75, ease));
}

#[test]
fn tempo_rows_carry_shape() {
    let (s, seq, _) = lane();
    let rows = s.sequence_info(seq).unwrap().tempo;
    assert!(rows.iter().all(|p| p.shape == SegmentShapeRow::Hold));
    let tempo = vec![
        TempoPointRow {
            tick: 0,
            bpm: 100.,
            shape: SegmentShapeRow::Straight,
        },
        TempoPointRow {
            tick: 960,
            bpm: 120.,
            shape: SegmentShapeRow::EaseIn { bend: 300 },
        },
        TempoPointRow {
            tick: 1920,
            bpm: 140.,
            shape: SegmentShapeRow::Hold,
        },
    ];
    s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::SetTempo {
                seq,
                tempo: tempo.clone(),
            },
        },
        None,
    )
    .unwrap();
    assert_eq!(s.sequence_info(seq).unwrap().tempo, tempo);
}
