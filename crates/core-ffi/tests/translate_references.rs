//! The reference edits of the gap slice (Task 14, M11), by the reference's
//! event id, and Make Reference over named tracks and a range, on the
//! fixture song: each does what it says through the translator table
//! (`Session::run_translated`), the ask rule (spec §5.3) follows the
//! track's owner, and hostile input is a `Model` error that changes
//! nothing.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, int, text};
use vizdaw_ffi::control::{ControlArg, ControlValue};
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::{Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// A quarter note in ticks.
const Q: u64 = 15_360;

/// One test at a time; offline; the test plug-ins in the catalog.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn planned(id: &str, args: Vec<ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

fn preview(s: &Session, plan: Vec<PlannedRow>) -> PreviewRow {
    s.co_producer_preview(plan).expect("the preview")
}

/// A signed whole-number argument.
fn signed(name: &str, value: i64) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Int { value },
    }
}

fn set_reference(event: u64, length: i64, loops: i64, transpose: i64) -> Vec<PlannedRow> {
    planned(
        "sequence.set_reference",
        vec![
            int("event", event),
            signed("length", length),
            signed("loop_count", loops),
            signed("transpose", transpose),
        ],
    )
}

fn private_copy(event: u64) -> Vec<PlannedRow> {
    planned("sequence.make_private_copy", vec![int("event", event)])
}

fn flatten(event: u64) -> Vec<PlannedRow> {
    planned("sequence.flatten", vec![int("event", event)])
}

fn re_point(event: u64, target: u64) -> Vec<PlannedRow> {
    planned(
        "sequence.re_point",
        vec![int("event", event), int("target", target)],
    )
}

fn make_reference(seq: u64, lanes: &str, start: u64, end: u64) -> Vec<PlannedRow> {
    planned(
        "sequence.make_reference",
        vec![
            int("seq", seq),
            text("lanes", lanes),
            int("start", start),
            int("end", end),
        ],
    )
}

/// Runs `plan`'s one command for real.
fn run(s: &Session, plan: Vec<PlannedRow>) {
    let row = plan.into_iter().next().unwrap();
    s.run_translated(row.id.clone(), row.args.clone())
        .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
}

/// The event `id` wherever it is in `seq`.
fn event(s: &Session, seq: u64, id: u64) -> Option<EventRow> {
    s.lanes(seq).unwrap().into_iter().find_map(|l| {
        s.lane_events(seq, l.id)
            .unwrap()
            .events
            .into_iter()
            .find(|e| e.id == id)
    })
}

/// The lane `event` sits on in `seq`.
fn lane_of(s: &Session, seq: u64, id: u64) -> u64 {
    s.lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| {
            s.lane_events(seq, l.id)
                .unwrap()
                .events
                .iter()
                .any(|e| e.id == id)
        })
        .expect("the event's lane")
        .id
}

fn kinds(s: &Session, seq: u64, lane: u64, kind: EventKindRow) -> Vec<EventRow> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == kind)
        .collect()
}

fn seq_ids(s: &Session) -> Vec<u64> {
    s.snapshot()
        .unwrap()
        .sequences
        .iter()
        .map(|q| q.id)
        .collect()
}

#[test]
fn reference_edits_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let own = fx.own_reference;
    let track = lane_of(&s, fx.seq, own);

    run(&s, set_reference(own, 8 * Q as i64, 2, 3));
    let r = event(&s, fx.seq, own).unwrap();
    assert_eq!(
        (r.ref_length, r.ref_loops, r.ref_transpose),
        (Some(8 * Q as i64), 2, 3)
    );
    // Not given stays; 0 is the sequence's own length, 0 loops is Fill.
    run(
        &s,
        planned(
            "sequence.set_reference",
            vec![int("event", own), signed("transpose", -2)],
        ),
    );
    let r = event(&s, fx.seq, own).unwrap();
    assert_eq!(
        (r.ref_length, r.ref_loops, r.ref_transpose),
        (Some(8 * Q as i64), 2, -2)
    );
    run(&s, set_reference(own, 0, 0, 0));
    let r = event(&s, fx.seq, own).unwrap();
    assert_eq!((r.ref_length, r.ref_loops, r.ref_transpose), (None, 0, 0));

    run(&s, re_point(own, fx.referenced_seq));
    assert_eq!(
        event(&s, fx.seq, own).unwrap().ref_seq,
        Some(fx.referenced_seq)
    );

    let before = seq_ids(&s);
    run(&s, private_copy(own));
    let copy = event(&s, fx.seq, own).unwrap().ref_seq.unwrap();
    assert!(!before.contains(&copy), "a new sequence");
    let name = s
        .snapshot()
        .unwrap()
        .sequences
        .into_iter()
        .find(|q| q.id == copy)
        .unwrap()
        .name;
    assert_eq!(name, "Groove (copy)");

    run(&s, flatten(own));
    assert!(event(&s, fx.seq, own).is_none(), "the reference is gone");
    assert!(
        kinds(&s, fx.seq, track, EventKindRow::Note).len() > 4,
        "its notes are inlined on its track"
    );
}

#[test]
fn make_reference_over_named_tracks_leaves_the_selection_alone() {
    let _g = serial();
    let (s, fx) = fixture();
    let elsewhere = SelectionRow {
        time_range: Some(TickRange {
            start: 8 * Q as i64,
            end: 12 * Q as i64,
        }),
        lanes: vec![LaneRef {
            seq: fx.seq,
            lane: fx.composers_midi,
        }],
        events: vec![],
    };
    s.set_selection(elsewhere.clone()).unwrap();
    let before = seq_ids(&s);
    let notes: Vec<u64> = kinds(&s, fx.seq, fx.own_midi, EventKindRow::Note)
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(notes.len(), 4);
    run(
        &s,
        make_reference(fx.seq, &fx.own_midi.to_string(), 0, 2 * Q),
    );
    assert_eq!(s.selection().unwrap(), elsewhere, "the selection stays");
    // The notes in [0, 2Q) moved; a reference to the new sequence took
    // their place.
    let left = kinds(&s, fx.seq, fx.own_midi, EventKindRow::Note);
    assert_eq!(left.len(), 2);
    let refs = kinds(&s, fx.seq, fx.own_midi, EventKindRow::Reference);
    assert_eq!(refs.len(), 1);
    let made: Vec<u64> = seq_ids(&s)
        .into_iter()
        .filter(|q| !before.contains(q))
        .collect();
    assert_eq!(made.len(), 1);
    assert_eq!(refs[0].ref_seq, Some(made[0]));
    assert_eq!(refs[0].tick, 0);
    let new_lane = s.lanes(made[0]).unwrap()[0].id;
    assert_eq!(kinds(&s, made[0], new_lane, EventKindRow::Note).len(), 2);
}

/// Spec §12 C4: Make Reference's new tracks are copies, so they keep
/// their source's owner flag inside a request.
#[test]
fn make_references_new_tracks_keep_their_sources_owner() {
    let _g = serial();
    let (s, fx) = fixture();
    for (lane, ours) in [(fx.composers_midi, false), (fx.own_midi, true)] {
        let before = seq_ids(&s);
        s.co_producer_begin("a reference".into()).unwrap();
        s.co_producer_enter("2026-12-14 13-00".into()).unwrap();
        run(&s, make_reference(fx.seq, &lane.to_string(), 0, 4 * Q));
        s.co_producer_leave();
        s.co_producer_end().unwrap();
        let made: Vec<u64> = seq_ids(&s)
            .into_iter()
            .filter(|q| !before.contains(q))
            .collect();
        assert_eq!(made.len(), 1);
        let new_lane = &s.lanes(made[0]).unwrap()[0];
        assert_eq!(new_lane.co_producer, ours, "copy of {lane}");
    }
}

#[test]
fn reference_edits_follow_the_track_owner() {
    let _g = serial();
    let (s, fx) = fixture();
    let (own, theirs) = (fx.own_reference, fx.composers_reference);
    // On Co-Producer's own track: no yes.
    for plan in [
        set_reference(own, 8 * Q as i64, 2, 3),
        re_point(own, fx.referenced_seq),
        private_copy(own),
    ] {
        let id = plan[0].id.clone();
        let p = preview(&s, plan);
        assert!(!p.needs_yes, "{id}: {p:?}");
        assert!(!p.items.is_empty(), "{id}: {p:?}");
    }
    // On the composer's track: always.
    for plan in [
        set_reference(theirs, 8 * Q as i64, 2, 3),
        re_point(theirs, fx.second_seq),
        private_copy(theirs),
        flatten(theirs),
        make_reference(fx.seq, &fx.composers_midi.to_string(), 0, 4 * Q),
    ] {
        let id = plan[0].id.clone();
        let p = preview(&s, plan);
        assert!(p.needs_yes, "{id}: {p:?}");
        assert!(p.items.iter().any(|i| i.composers_work), "{id}: {p:?}");
    }
    // Accepted (pre-flight F8): flattening an own reference and making a
    // reference over Co-Producer's own notes ask too, since content leaves
    // the own track (`removes`); "own→own moves need no yes" is a backlog
    // item.
    for plan in [
        flatten(own),
        make_reference(fx.seq, &fx.own_midi.to_string(), 0, 4 * Q),
    ] {
        let id = plan[0].id.clone();
        let p = preview(&s, plan);
        assert!(p.needs_yes, "{id}: {p:?}");
    }
}

#[test]
fn reference_edits_show_their_parts_on_the_sheet() {
    let _g = serial();
    let (s, fx) = fixture();
    let own = fx.own_reference;
    let has = |plan, words: &str| {
        let p = preview(&s, plan);
        assert!(
            p.items.iter().any(|i| i.change.contains(words)),
            "{words}: {p:?}"
        );
    };
    has(
        set_reference(own, 8 * Q as i64, 1, 3),
        "reference to \"Beat\" changed (length, transpose)",
    );
    has(
        re_point(own, fx.referenced_seq),
        "reference to \"Beat\" re-pointed to \"Groove\"",
    );
    has(
        private_copy(own),
        "reference to \"Beat\" made a private copy",
    );
    has(flatten(own), "reference to \"Beat\" flattened");
}

#[test]
fn references_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let (own, theirs) = (fx.own_reference, fx.composers_reference);
    let lanes = fx.own_midi.to_string();
    let cases: Vec<(Vec<PlannedRow>, &str)> = vec![
        // A region where a reference is wanted.
        (flatten(fx.own_region), "`event` must be a reference"),
        (private_copy(fx.own_region), "`event` must be a reference"),
        (
            set_reference(fx.own_region, 0, 1, 0),
            "`event` must be a reference",
        ),
        (
            re_point(fx.own_region, fx.second_seq),
            "`event` must be a reference",
        ),
        (flatten(999_999), "`event` names no event"),
        (re_point(own, 999_999), "`target` names no sequence"),
        // A target that would loop: Song plays Groove, which would play
        // Song; Song cannot play itself.
        (re_point(own, fx.seq), "`target`"),
        (re_point(theirs, fx.seq), "`target`"),
        (
            planned("sequence.set_reference", vec![int("event", own)]),
            "give at least one of `length`, `loop_count` and `transpose`",
        ),
        (set_reference(own, -1, 1, 0), "`length`"),
        (set_reference(own, 0, -1, 0), "`loop_count`"),
        (set_reference(own, 0, 1 << 21, 0), "`loop_count`"),
        (set_reference(own, 0, 1, 200), "`transpose`"),
        (make_reference(999_999, &lanes, 0, Q), "`seq`"),
        (make_reference(fx.seq, "999999", 0, Q), "`lanes`"),
        (make_reference(fx.seq, "0,x", 0, Q), "`lanes`"),
        (make_reference(fx.seq, &lanes, Q, Q), "`end`"),
        (make_reference(fx.referenced_seq, &lanes, 0, Q), "`lanes`"),
        (
            planned(
                "sequence.make_reference",
                vec![int("seq", fx.seq), text("lanes", &lanes)],
            ),
            "`start`",
        ),
    ];
    for (plan, words) in cases {
        let row = plan.into_iter().next().unwrap();
        match s.run_translated(row.id.clone(), row.args.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(words), "{row:?}: {message}")
            }
            other => panic!("{row:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{row:?} changed the song");
    }
}
