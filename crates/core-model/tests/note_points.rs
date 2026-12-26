//! A note's per-note points follow its length: shortening a note drops the
//! points past its new end, however it is shortened.

use core_model::command::{Command, Context, EventCmd, RegionCmd, SequenceCmd, apply, apply_in};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, PerNoteCtl, PerNoteKind};
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::modify::{DurationOp, Modify};
use core_model::rule::SelectMode;
use core_model::selection::{Selection, ViewFilter};
use core_model::time::{PPQ, Tick};

const BEND: PerNoteKind = PerNoteKind::PitchBend;
const TIMBRE: PerNoteKind = PerNoteKind::Registered(74);

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

/// A quarter note at beat 1 with bends at 0, 1/4, 1/2 and 3/4 of it, and
/// one timbre value at its start.
fn song() -> (Document, EventId) {
    let d = run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "A".into() }),
    );
    let mut body = EventBody::note(60, 100, Tick(PPQ));
    if let EventBody::Note { per_note, .. } = &mut body {
        per_note.push_back(point(TIMBRE, 0, 9));
        for (i, v) in [(0, 1), (1, 2), (2, 3), (3, 4)] {
            per_note.push_back(point(BEND, i * PPQ / 4, v));
        }
    }
    let d = run(
        &d,
        Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![EventSpec::new(Tick(PPQ), body)],
        }),
    );
    let id = note_id(&d);
    (d, id)
}

fn point(kind: PerNoteKind, offset: i64, value: u32) -> PerNoteCtl {
    PerNoteCtl {
        kind,
        offset: Tick(offset),
        value,
    }
}

fn events(d: &Document) -> Vec<core_model::event::Event> {
    (0..64)
        .filter_map(|i| d.event(EventId(i)).ok().map(|(e, _)| e.clone()))
        .collect()
}

fn note_id(d: &Document) -> EventId {
    events(d)
        .iter()
        .find(|e| matches!(e.body, EventBody::Note { .. }))
        .unwrap()
        .id
}

fn bends(d: &Document, id: EventId) -> Vec<(i64, u32)> {
    points(d, id, BEND)
}

fn points(d: &Document, id: EventId, kind: PerNoteKind) -> Vec<(i64, u32)> {
    match &d.event(id).unwrap().0.body {
        EventBody::Note { per_note, .. } => per_note
            .iter()
            .filter(|p| p.kind == kind)
            .map(|p| (p.offset.0, p.value))
            .collect(),
        b => panic!("{b:?}"),
    }
}

fn modified(d: &Document, id: EventId, m: Modify) -> Document {
    let selection = Selection {
        time_range: None,
        lanes: [(SeqId(0), LaneId(0))].into_iter().collect(),
        events: [id].into_iter().collect(),
    };
    apply_in(
        d,
        Context {
            selection: &selection,
            filter: &ViewFilter::default(),
        },
        &Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(m),
            to_copy: false,
        },
    )
    .unwrap()
    .doc
}

const Q4: i64 = PPQ / 4;

#[test]
fn resizing_a_note_shorter_drops_the_points_past_its_end() {
    let (d, id) = song();
    let d = run(
        &d,
        Command::Event(EventCmd::Resize {
            events: vec![id],
            delta: Tick(-PPQ / 2),
        }),
    );
    // The point at the new note-off has no effect, so it goes too.
    assert_eq!(bends(&d, id), [(0, 1), (Q4, 2)]);
    assert_eq!(points(&d, id, TIMBRE), [(0, 9)]);
}

#[test]
fn setting_a_shorter_duration_drops_the_points_past_its_end() {
    let (d, id) = song();
    let d = run(
        &d,
        Command::Event(EventCmd::SetDuration {
            events: vec![id],
            duration: Tick(Q4 + 1),
        }),
    );
    assert_eq!(bends(&d, id), [(0, 1), (Q4, 2)]);
}

#[test]
fn a_list_edit_that_shortens_a_note_drops_the_points_past_its_end() {
    let (d, id) = song();
    let mut spec = d.event(id).unwrap().0.spec();
    if let EventBody::Note { duration, .. } = &mut spec.body {
        *duration = Tick(Q4);
    }
    let d = run(&d, Command::Event(EventCmd::Replace { event: id, spec }));
    assert_eq!(bends(&d, id), [(0, 1)]);
}

#[test]
fn modify_duration_drops_the_points_past_the_end() {
    let (d, id) = song();
    let d = modified(&d, id, Modify::Duration(DurationOp::ScalePercent(50)));
    assert_eq!(bends(&d, id), [(0, 1), (Q4, 2)]);
}

#[test]
fn a_longer_or_moved_note_keeps_every_point() {
    let (d, id) = song();
    let before = bends(&d, id);
    let d = run(
        &d,
        Command::Event(EventCmd::Resize {
            events: vec![id],
            delta: Tick(PPQ),
        }),
    );
    assert_eq!(bends(&d, id), before);
    let d = run(
        &d,
        Command::Event(EventCmd::Nudge {
            events: vec![id],
            ticks: Tick(7),
            semitones: 1,
        }),
    );
    assert_eq!(bends(&d, id), before);
}

#[test]
fn splitting_a_region_drops_the_points_past_the_cut() {
    let (d, id) = song();
    let region = d.event(id).unwrap().0.region.unwrap();
    let d = run(
        &d,
        Command::Region(RegionCmd::Split {
            regions: vec![region],
            at: Tick(PPQ + PPQ / 2),
        }),
    );
    assert_eq!(bends(&d, id), [(0, 1), (Q4, 2)]);
}

#[test]
fn scaling_time_scales_the_points_with_the_note() {
    let (d, id) = song();
    let half = modified(
        &d,
        id,
        Modify::ScaleTime {
            num: 1,
            den: 2,
            anchor: Tick(PPQ),
        },
    );
    let e = Q4 / 2;
    assert_eq!(bends(&half, id), [(0, 1), (e, 2), (2 * e, 3), (3 * e, 4)]);
    let twice = modified(
        &d,
        id,
        Modify::ScaleTime {
            num: 2,
            den: 1,
            anchor: Tick(PPQ),
        },
    );
    let h = Q4 * 2;
    assert_eq!(bends(&twice, id), [(0, 1), (h, 2), (2 * h, 3), (3 * h, 4)]);
}

#[test]
fn scaling_time_keeps_one_value_per_kind_and_tick() {
    let (d, id) = song();
    // The quarter note becomes 2 ticks: bends 1 and 2 land on tick 0,
    // 3 and 4 on tick 1. The later of each two is the one heard.
    let d = modified(
        &d,
        id,
        Modify::ScaleTime {
            num: 2,
            den: u32::try_from(PPQ).unwrap(),
            anchor: Tick(PPQ),
        },
    );
    assert_eq!(bends(&d, id), [(0, 2), (1, 4)]);
    assert_eq!(points(&d, id, TIMBRE), [(0, 9)]);
}

#[test]
fn trimming_the_start_keeps_the_points_where_they_sound() {
    let (d, id) = song();
    // Halfway between the second and third bend: the second is the value
    // in force at the new start.
    let cut = Q4 + Q4 / 2;
    let d = modified(&d, id, Modify::TrimStart { delta: Tick(cut) });
    assert_eq!(
        bends(&d, id),
        [(0, 2), (2 * Q4 - cut, 3), (3 * Q4 - cut, 4)]
    );
    assert_eq!(points(&d, id, TIMBRE), [(0, 9)]);
}

#[test]
fn trimming_the_start_earlier_keeps_the_points_where_they_sound() {
    let (d, id) = song();
    let d = modified(&d, id, Modify::TrimStart { delta: Tick(-Q4) });
    assert_eq!(
        bends(&d, id),
        [(Q4, 1), (2 * Q4, 2), (3 * Q4, 3), (4 * Q4, 4)]
    );
}
