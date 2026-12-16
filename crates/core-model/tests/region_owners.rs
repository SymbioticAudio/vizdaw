//! The ownership rule (MIDI regions plan Task 4): inserted events and every
//! tick change go through one rule. An event stays in its region while its
//! tick is inside, moves to another region it lands in, else its region
//! grows to the bar line (unless that overlaps a neighbour), else it gets a
//! new whole-bar region named after the track.

use core_model::automation::AutomationTarget;
use core_model::command::{Command, Context, EventCmd, LaneCmd, SequenceCmd, apply, apply_in};
use core_model::document::Document;
use core_model::event::{Event, EventBody, EventSpec};
use core_model::history::History;
use core_model::ids::{AnyId, EventId, LaneId, SeqId, StripId};
use core_model::midi_region::window;
use core_model::modify::{Modify, Quantize};
use core_model::rule::SelectMode;
use core_model::selection::{Selection, ViewFilter};
use core_model::time::{PPQ, Tick};

const Q: i64 = PPQ;
/// One 4/4 bar (the default meter).
const BAR: i64 = 4 * Q;

fn run(d: &Document, c: EventCmd) -> Document {
    apply(d, &Command::Event(c)).unwrap().doc
}

/// A song "S" with one empty lane.
fn song() -> Document {
    apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc
}

fn note(tick: i64, dur: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(60, 0x8000, Tick(dur)))
}

fn region(tick: i64, length: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::midi_region(Tick(length)))
}

/// `specs` inserted on lane 0's active take; the document, the new event
/// ids in creation order, and the created ids that are not one of the
/// specs (the regions the rule made).
fn insert(d: &Document, specs: Vec<EventSpec>) -> (Document, Vec<EventId>) {
    let n = specs.len();
    let a = apply(
        d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: specs,
        }),
    )
    .unwrap();
    let ids: Vec<EventId> = a
        .report
        .created
        .iter()
        .filter_map(|id| match id {
            AnyId::Event(e) => Some(*e),
            _ => None,
        })
        .collect();
    assert!(ids.len() >= n);
    (a.doc, ids)
}

fn ev(d: &Document, id: EventId) -> Event {
    d.event(id).unwrap().0.clone()
}

/// The MIDI regions of lane 0's active take, as `(id, start, end)`.
fn regions(d: &Document) -> Vec<(EventId, i64, i64)> {
    let lane = d.lane(SeqId(0), LaneId(0)).unwrap();
    lane.active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| window(e).map(|(s, x)| (e.id, s.0, x.0)))
        .collect()
}

fn region_name(d: &Document, id: EventId) -> Option<String> {
    match &ev(d, id).body {
        EventBody::MidiRegion { name, .. } => name.clone(),
        b => panic!("not a region: {b:?}"),
    }
}

/// Every owned event's owner is a region on its take whose window holds
/// its tick.
fn assert_in_owner(d: &Document, id: EventId) {
    let (e, loc) = d.event(id).unwrap();
    let owner = e.region.unwrap_or_else(|| panic!("{id:?} has no owner"));
    let (r, rloc) = d.event(owner).unwrap();
    assert_eq!(
        (rloc.seq, rloc.lane, rloc.take),
        (loc.seq, loc.lane, loc.take)
    );
    let (s, x) = window(r).unwrap();
    assert!(
        s <= e.tick && e.tick < x,
        "{id:?} at {} outside its region [{}, {})",
        e.tick.0,
        s.0,
        x.0
    );
}

#[test]
fn a_note_drawn_inside_a_region_joins_it() {
    let (d, ids) = insert(&song(), vec![region(0, BAR)]);
    let r = ids[0];
    let (d, ids) = insert(&d, vec![note(Q, Q)]);
    assert_eq!(ids.len(), 1, "no new region");
    assert_eq!(ev(&d, ids[0]).region, Some(r));
    assert_eq!(regions(&d), vec![(r, 0, BAR)]);
}

#[test]
fn a_note_drawn_in_an_overlap_joins_the_latest_start() {
    let (d, ids) = insert(&song(), vec![region(0, 2 * BAR), region(BAR, 2 * BAR)]);
    let (_a, b) = (ids[0], ids[1]);
    let (d, ids) = insert(&d, vec![note(BAR + Q, Q)]);
    assert_eq!(ids.len(), 1);
    assert_eq!(ev(&d, ids[0]).region, Some(b));
}

#[test]
fn a_note_drawn_in_empty_space_gets_whole_bar_region() {
    // Bar 3 beat 2 (bars count from 1 at tick 0), lasting 2 bars: it ends
    // in bar 5, so the region covers bars 3, 4 and 5 whole.
    let at = 2 * BAR + Q;
    let (d, ids) = insert(&song(), vec![note(at, 2 * BAR)]);
    assert_eq!(ids.len(), 2, "the note and its new region");
    let (n, r) = (ids[0], ids[1]);
    assert_eq!(ev(&d, n).region, Some(r));
    assert_eq!(regions(&d), vec![(r, 2 * BAR, 5 * BAR)]);
    let track = d.lane(SeqId(0), LaneId(0)).unwrap().name.clone();
    assert_eq!(region_name(&d, r), Some(track));
}

#[test]
fn a_track_name_no_region_may_carry_leaves_the_new_region_unnamed() {
    // Adding a track takes "Tab\there"; a region name may not hold it, so
    // the drawn region has no name rather than refusing the note.
    let a = apply(
        &song(),
        &Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Tab\there".into(),
            index: None,
        }),
    )
    .unwrap();
    let Some(AnyId::Lane(lane)) = a.report.created.first().copied() else {
        panic!("{:?}", a.report.created)
    };
    let a = apply(
        &a.doc,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane,
            events: vec![note(0, Q)],
        }),
    )
    .unwrap();
    let Some(AnyId::Event(r)) = a.report.created.get(1).copied() else {
        panic!("{:?}", a.report.created)
    };
    assert_eq!(region_name(&a.doc, r), None);
}

#[test]
fn a_moved_note_changes_owner_when_it_lands_in_another_region() {
    let (d, ids) = insert(&song(), vec![region(0, BAR), region(2 * BAR, BAR)]);
    let (a, b) = (ids[0], ids[1]);
    let (d, ids) = insert(&d, vec![note(Q, Q)]);
    let n = ids[0];
    assert_eq!(ev(&d, n).region, Some(a));
    let d = run(
        &d,
        EventCmd::Move {
            events: vec![n],
            delta: Tick(2 * BAR),
            to_lane: None,
        },
    );
    assert_eq!(ev(&d, n).region, Some(b));
    assert_eq!(regions(&d), vec![(a, 0, BAR), (b, 2 * BAR, 3 * BAR)]);
}

#[test]
fn a_note_moved_before_its_region_grows_the_start_to_the_bar_line() {
    let (d, ids) = insert(&song(), vec![region(BAR, BAR)]);
    let r = ids[0];
    let (d, ids) = insert(&d, vec![note(BAR + Q, Q)]);
    let n = ids[0];
    let d = run(
        &d,
        EventCmd::Move {
            events: vec![n],
            delta: Tick(-2 * Q),
            to_lane: None,
        },
    );
    assert_eq!(ev(&d, n).region, Some(r));
    assert_eq!(regions(&d), vec![(r, 0, 2 * BAR)]);
}

#[test]
fn a_note_moved_past_a_neighbour_gets_a_new_region_instead_of_overlapping() {
    let (d, ids) = insert(&song(), vec![region(0, BAR), region(2 * BAR, BAR)]);
    let (a, b) = (ids[0], ids[1]);
    let (d, ids) = insert(&d, vec![note(Q, Q)]);
    let n = ids[0];
    let a2 = apply(
        &d,
        &Command::Event(EventCmd::Move {
            events: vec![n],
            delta: Tick(4 * BAR),
            to_lane: None,
        }),
    )
    .unwrap();
    let d = a2.doc;
    let owner = ev(&d, n).region.unwrap();
    assert!(owner != a && owner != b);
    assert!(a2.report.created.contains(&AnyId::Event(owner)));
    assert_eq!(
        regions(&d),
        vec![
            (a, 0, BAR),
            (b, 2 * BAR, 3 * BAR),
            (owner, 4 * BAR, 5 * BAR)
        ]
    );
}

#[test]
fn a_note_resized_past_its_region_end_grows_it_to_the_bar_line() {
    let (d, ids) = insert(&song(), vec![region(0, BAR)]);
    let r = ids[0];
    let (d, ids) = insert(&d, vec![note(3 * Q, Q / 2)]);
    let n = ids[0];
    let d = run(
        &d,
        EventCmd::Resize {
            events: vec![n],
            delta: Tick(Q),
        },
    );
    assert_eq!(ev(&d, n).region, Some(r));
    assert_eq!(regions(&d), vec![(r, 0, 2 * BAR)]);
}

#[test]
fn a_note_resized_into_a_neighbour_is_cut_not_grown() {
    let (d, ids) = insert(&song(), vec![region(0, BAR), region(BAR, BAR)]);
    let (a, b) = (ids[0], ids[1]);
    let (d, ids) = insert(&d, vec![note(3 * Q, Q / 2)]);
    let n = ids[0];
    let d = run(
        &d,
        EventCmd::Resize {
            events: vec![n],
            delta: Tick(Q),
        },
    );
    assert_eq!(ev(&d, n).region, Some(a));
    assert_eq!(regions(&d), vec![(a, 0, BAR), (b, BAR, 2 * BAR)]);
}

#[test]
fn a_nudged_note_never_goes_silent() {
    let specs: Vec<EventSpec> = (0..16).map(|i| note(i * 3 * Q, Q / 2)).collect();
    let (mut d, ids) = insert(&song(), specs);
    let notes: Vec<EventId> = ids[..16].to_vec();
    // A fixed pseudo-random walk: 64 nudges of one note each by ±PPQ.
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..64 {
        let pick = notes[(next() % 16) as usize];
        let ticks = if next() % 2 == 0 { Tick(Q) } else { Tick(-Q) };
        d = run(
            &d,
            EventCmd::Nudge {
                events: vec![pick],
                ticks,
                semitones: 0,
            },
        );
        for n in &notes {
            assert_in_owner(&d, *n);
        }
    }
}

#[test]
fn a_note_moved_to_another_track_finds_a_region_there() {
    let d = song();
    let d = apply(
        &d,
        &Command::Lane(core_model::command::LaneCmd::Add {
            seq: SeqId(0),
            name: "Two".into(),
            index: None,
        }),
    )
    .unwrap()
    .doc;
    let two = d.sequence(SeqId(0)).unwrap().lanes[1].id;
    let (d, ids) = insert(&d, vec![note(Q, Q)]);
    let n = ids[0];
    let d = run(
        &d,
        EventCmd::Move {
            events: vec![n],
            delta: Tick(0),
            to_lane: Some((SeqId(0), two)),
        },
    );
    assert_in_owner(&d, n);
    let owner = ev(&d, n).region.unwrap();
    assert_eq!(region_name(&d, owner), Some("Two".into()));
}

#[test]
fn a_duplicate_joins_its_source_region_or_grows_it() {
    let (d, ids) = insert(&song(), vec![note(Q, Q)]);
    let (n, r) = (ids[0], ids[1]);
    let a = apply(
        &d,
        &Command::Event(EventCmd::Duplicate {
            events: vec![n],
            ticks: Tick(BAR),
            semitones: 0,
        }),
    )
    .unwrap();
    let copy = match a.report.created[0] {
        AnyId::Event(e) => e,
        _ => panic!(),
    };
    assert_eq!(ev(&a.doc, copy).region, Some(r));
    assert_eq!(regions(&a.doc), vec![(r, 0, 2 * BAR)]);
}

#[test]
fn an_edited_event_keeps_its_owner() {
    let (d, ids) = insert(&song(), vec![note(Q, Q)]);
    let (n, r) = (ids[0], ids[1]);
    let d = run(
        &d,
        EventCmd::Replace {
            event: n,
            spec: note(2 * Q, Q),
        },
    );
    assert_eq!(ev(&d, n).region, Some(r));
    assert_eq!(regions(&d), vec![(r, 0, BAR)]);
}

#[test]
fn quantize_rehomes_moved_notes() {
    let (d, ids) = insert(&song(), vec![region(0, BAR), region(BAR, BAR)]);
    let (a, b) = (ids[0], ids[1]);
    let (d, ids) = insert(&d, vec![note(BAR - 10, 5)]);
    let n = ids[0];
    assert_eq!(ev(&d, n).region, Some(a));
    let sel = Selection {
        time_range: None,
        lanes: [(SeqId(0), LaneId(0))].into_iter().collect(),
        events: [n].into_iter().collect(),
    };
    let filter = ViewFilter::default();
    let out = apply_in(
        &d,
        Context {
            selection: &sel,
            filter: &filter,
        },
        &Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(Modify::Quantize(Quantize::Grid {
                grid: Tick(Q),
                strength: 100,
            })),
            to_copy: false,
        },
    )
    .unwrap();
    assert_eq!(ev(&out.doc, n).tick, Tick(BAR));
    assert_eq!(ev(&out.doc, n).region, Some(b));
}

#[test]
fn automation_inserts_stay_unowned() {
    let spec = EventSpec::new(
        Tick(Q),
        EventBody::automation(AutomationTarget::StripFader(StripId(0)), 0.5),
    );
    let (d, ids) = insert(&song(), vec![spec]);
    assert_eq!(ids.len(), 1, "no region");
    assert_eq!(ev(&d, ids[0]).region, None);
    assert!(regions(&d).is_empty());
}

#[test]
fn insert_undoes_in_one_step_with_its_new_region() {
    let d = song();
    let mut h = History::new(d.clone());
    let cmd = Command::Event(EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(0),
        events: vec![note(Q, Q)],
    });
    h.execute(&cmd, &ViewFilter::default()).unwrap();
    assert_eq!(h.doc().all_events().count(), 2);
    assert_eq!(regions(h.doc()).len(), 1);
    assert_eq!(h.undo_depth(), 1);
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
    assert_eq!(h.doc().all_events().count(), 0);
}
