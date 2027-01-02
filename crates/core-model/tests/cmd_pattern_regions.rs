//! Region edits keep the pattern (step sequencer plan Task 3): what a
//! pattern plays stays in place when its region is trimmed, split, moved
//! into a reference or flattened, and no edit loses or doubles it.

use core_model::ModelError;
use core_model::command::event::PATTERNS_LEFT;
use core_model::command::region::{CONVERT_TO_JOIN, UNLOOP_TO_SPLIT};
use core_model::command::{
    Applied, Command, Context, DrumCmd, EventCmd, LaneCmd, ReferenceCmd, RegionCmd, RoutingCmd,
    SequenceCmd, apply, apply_in,
};
use core_model::document::{DestKind, Document};
use core_model::event::{Event, EventBody, EventKind, EventSpec, LoopCount};
use core_model::file::{from_json, to_json};
use core_model::history::History;
use core_model::ids::{AnyId, DestId, DrumRowId, EventId, LaneId, SeqId, StepRowId};
use core_model::modify::{Modify, ValueOp};
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::query::flatten;
use core_model::rule::SelectMode;
use core_model::rules::validate;
use core_model::selection::{Selection, ViewFilter};
use core_model::time::Tick;
use proptest::prelude::*;
use std::sync::Arc;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const ONCE: LoopCount = LoopCount::Count(1);
/// The refusal of an edit that would make two rows of a pattern equal.
const EQUAL_ROWS: &str = "Two rows of \"Beat\" would play the same note. Nothing was changed.";
/// What `x..` in sixteenths plays in one bar.
const SIX: [i64; 6] = [0, 11_520, 23_040, 34_560, 46_080, 57_600];

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

fn song() -> Document {
    let new = SequenceCmd::New { name: "S".into() };
    run(&Document::new(), Command::Sequence(new))
}

fn row(note: u8, size: StepSize, steps: &str) -> StepRow {
    StepRow {
        id: StepRowId(u64::from(note)),
        name: "Kick".into(),
        note,
        dest: None,
        mute: false,
        size,
        hit_len: 50,
        steps: steps
            .chars()
            .map(|c| Step {
                velocity: if c == 'x' { NEW_HIT } else { 0 },
                repeats: 1,
            })
            .collect(),
    }
}

fn region(tick: i64, length: i64, loop_count: LoopCount, rows: Vec<StepRow>) -> EventSpec {
    let pattern = StepPattern {
        phase: Tick(0),
        swing: 50,
        rows,
    };
    let body = EventBody::MidiRegion {
        length: Tick(length),
        name: Some("Beat".into()),
        loop_count,
        fill_cap: None,
        pattern: Some(Arc::new(pattern)),
    };
    EventSpec::new(Tick(tick), body)
}

fn three() -> Vec<StepRow> {
    vec![row(36, StepSize::Sixteenth, "x..")]
}

fn note(tick: i64, pitch: u8) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 100, Tick(Q / 2)))
}

fn insert(d: &Document, specs: Vec<EventSpec>) -> Document {
    let insert = EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(0),
        events: specs,
    };
    run(d, Command::Event(insert))
}

/// `x..` over the bar at 0, and its region.
fn beat(loop_count: LoopCount) -> (Document, EventId) {
    let d = insert(&song(), vec![region(0, BAR, loop_count, three())]);
    let id = events(&d)[0].id;
    (d, id)
}

fn events_on(d: &Document, lane: LaneId) -> Vec<Event> {
    let lane = d.lane(SeqId(0), lane).unwrap();
    lane.active().unwrap().events.values().cloned().collect()
}

fn events(d: &Document) -> Vec<Event> {
    events_on(d, LaneId(0))
}

/// `(id, start, length, phase)` of the track's patterns.
fn patterns(d: &Document) -> Vec<(EventId, i64, i64, i64)> {
    events(d)
        .iter()
        .filter_map(|e| {
            let EventBody::MidiRegion { length, .. } = e.body else {
                return None;
            };
            Some((e.id, e.tick.0, length.0, e.pattern()?.phase.0))
        })
        .collect()
}

/// `(tick, pitch)` of what the song plays.
fn played(d: &Document) -> Vec<(i64, u8)> {
    let mut out: Vec<_> = flatten(d, SeqId(0), None, &ViewFilter::default())
        .unwrap()
        .map(|r| match r.body {
            EventBody::Note { pitch, .. } => (r.tick.0, pitch),
            other => panic!("{other:?}"),
        })
        .collect();
    out.sort();
    out
}

fn starts(d: &Document) -> Vec<i64> {
    played(d).iter().map(|p| p.0).collect()
}

/// The refusal of `c`, which leaves the song as it was.
fn refusal(d: &Document, c: Command) -> String {
    let mut h = History::new(d.clone());
    let why = h
        .execute(&c, &ViewFilter::default())
        .unwrap_err()
        .to_string();
    assert_eq!(h.doc(), d);
    why
}

/// Runs `c`, checks that one Undo restores the song, and that the result
/// is sound and opens again.
fn undoable(d: &Document, c: Command) -> Document {
    let mut h = History::new(d.clone());
    h.execute(&c, &ViewFilter::default()).unwrap();
    let out = h.doc().clone();
    sound(&out);
    h.undo().unwrap();
    assert_eq!(h.doc(), d);
    out
}

fn sound(d: &Document) {
    assert_eq!(validate(d), Vec::<String>::new());
    assert_eq!(&from_json(&to_json(d).unwrap()).unwrap(), d);
}

fn trim(region: EventId, start: i64, end: i64) -> Command {
    Command::Region(RegionCmd::Trim {
        region,
        start: Tick(start),
        length: Tick(end - start),
    })
}

fn split(region: EventId, at: i64) -> Command {
    Command::Region(RegionCmd::Split {
        regions: vec![region],
        at: Tick(at),
    })
}

fn split_every(region: EventId, every: i64) -> Command {
    Command::Region(RegionCmd::SplitEvery {
        region,
        every: Tick(every),
    })
}

fn make_reference(from: i64, to: i64) -> Command {
    Command::Reference(ReferenceCmd::FromRange {
        seq: SeqId(0),
        lanes: vec![LaneId(0)],
        range: (Tick(from), Tick(to)),
        per_lane: false,
        round_to_bars: false,
        loop_count: ONCE,
    })
}

fn has_reference(d: &Document) -> bool {
    events(d)
        .iter()
        .any(|e| matches!(e.body, EventBody::Reference { .. }))
}

#[test]
fn trimming_the_left_edge_keeps_the_groove() {
    let (d, id) = beat(ONCE);
    let cut = run(&d, trim(id, 3_840, BAR));
    assert_eq!(starts(&cut), SIX[1..]);
    let back = run(&cut, trim(id, 0, BAR));
    assert_eq!(events(&back), events(&d));
    assert_eq!(starts(&back), SIX);
    let early = run(&d, trim(id, -3_840, BAR));
    assert_eq!(patterns(&early), [(id, -3_840, BAR + 3_840, -3_840)]);
    assert_eq!(starts(&early), SIX);
}

#[test]
fn dragging_the_right_edge_out_adds_hits() {
    let (d, id) = beat(ONCE);
    let long = run(&d, trim(id, 0, 2 * BAR));
    let got = starts(&long);
    assert_eq!((got.len(), got.last()), (11, Some(&115_200)));
}

#[test]
fn moving_a_region_leaves_its_phase() {
    let (d, id) = beat(ONCE);
    let d = run(&d, trim(id, 3_840, BAR));
    let moved = run(
        &d,
        Command::Region(RegionCmd::Move {
            regions: vec![id],
            delta: Tick(BAR),
            to_lane: None,
        }),
    );
    assert_eq!(
        starts(&moved),
        SIX[1..].iter().map(|t| t + BAR).collect::<Vec<_>>()
    );
}

#[test]
fn a_split_plays_the_same() {
    let (d, id) = beat(ONCE);
    let two = undoable(&d, split(id, 30_720));
    let got = patterns(&two);
    let right = got[1].0;
    assert_eq!(got, [(id, 0, 30_720, 0), (right, 30_720, 30_720, 30_720)]);
    assert_eq!(starts(&two), SIX);
    // The halves are separate patterns.
    let mut spec = two.event(right).unwrap().0.spec();
    if let EventBody::MidiRegion {
        pattern: Some(p), ..
    } = &mut spec.body
    {
        Arc::make_mut(p).rows[0].steps[0].velocity = 0;
    }
    let edit = Command::Event(EventCmd::Replace { event: right, spec });
    assert_eq!(starts(&run(&two, edit)), SIX[..3]);
}

#[test]
fn split_every_plays_the_same() {
    let (d, id) = beat(ONCE);
    let eight = undoable(&d, split_every(id, 7_680));
    let phases: Vec<i64> = patterns(&eight).iter().map(|p| p.3).collect();
    assert_eq!(phases, (0..8).map(|i| i * 7_680).collect::<Vec<_>>());
    assert_eq!(starts(&eight), SIX);
}

#[test]
fn a_looped_pattern_is_not_split() {
    for lc in [LoopCount::Count(2), LoopCount::Fill] {
        let (d, id) = beat(lc);
        assert!(refusal(&d, split(id, 30_720)).contains(UNLOOP_TO_SPLIT));
        assert!(refusal(&d, split_every(id, 7_680)).contains(UNLOOP_TO_SPLIT));
    }
}

#[test]
fn join_with_a_pattern_is_refused() {
    assert_eq!(CONVERT_TO_JOIN, "Convert patterns to notes to join them");
    let join = |d: &Document| {
        let regions: Vec<EventId> = events(d)
            .iter()
            .filter(|e| matches!(e.body, EventBody::MidiRegion { .. }))
            .map(|e| e.id)
            .collect();
        assert_eq!(regions.len(), 2);
        Command::Region(RegionCmd::Join { regions })
    };
    let one = |tick| region(tick, BAR, ONCE, three());
    // With another pattern, and with a region of notes on either side. A
    // loop does not come first: it would have to be undone for nothing.
    let looped = region(0, BAR, LoopCount::Count(2), three());
    for specs in [
        vec![one(0), one(BAR)],
        vec![one(0), note(BAR, 60)],
        vec![note(0, 60), one(BAR)],
        vec![looped, one(4 * BAR)],
    ] {
        let d = insert(&song(), specs);
        assert!(refusal(&d, join(&d)).contains(CONVERT_TO_JOIN));
    }
}

#[test]
fn make_reference_keeps_the_part_outside() {
    let (d, id) = beat(ONCE);
    let out = undoable(&d, make_reference(Q, 46_080));
    assert!(has_reference(&out));
    assert_eq!(starts(&out), SIX);
    let got = patterns(&out);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], (id, 0, Q, 0));
    assert_eq!((got[1].1, got[1].2, got[1].3), (46_080, Q, 46_080));
}

#[test]
fn make_reference_cuts_only_the_edge_it_meets() {
    let (d, id) = beat(ONCE);
    for (from, to, stays) in [
        (0, 30_720, Some((30_720, 30_720, 30_720))),
        (30_720, BAR, Some((0, 30_720, 0))),
        (0, BAR, None),
        (-Q, 2 * BAR, None),
    ] {
        let out = undoable(&d, make_reference(from, to));
        assert!(has_reference(&out));
        assert_eq!(starts(&out), SIX, "{from}..{to}");
        let got: Vec<_> = patterns(&out).iter().map(|p| (p.1, p.2, p.3)).collect();
        assert_eq!(got, stays.into_iter().collect::<Vec<_>>(), "{from}..{to}");
    }
    // A pattern beside the range is left alone.
    let beside = undoable(&d, make_reference(BAR, 2 * BAR));
    assert_eq!(patterns(&beside), [(id, 0, BAR, 0)]);
}

#[test]
fn make_reference_leaves_a_pattern_whose_notes_are_hidden() {
    let (d, id) = beat(ONCE);
    let mut filter = ViewFilter::default();
    filter.hidden_kinds.insert(EventKind::Note);
    let mut selection = Selection {
        time_range: Some((Tick(0), Tick(30_720))),
        ..Selection::default()
    };
    selection.lanes.insert((SeqId(0), LaneId(0)));
    let make = Command::Reference(ReferenceCmd::FromSelection {
        seq: SeqId(0),
        per_lane: false,
        round_to_bars: false,
        loop_count: ONCE,
    });
    let with = |selection: &Selection| {
        let ctx = Context {
            selection,
            filter: &filter,
        };
        apply_in(&d, ctx, &make).unwrap().doc
    };
    let out = with(&selection);
    assert_eq!(patterns(&out), [(id, 0, BAR, 0)]);
    assert_eq!(starts(&out), SIX);
    // Selected, it goes, as a region does with the notes it hides.
    selection.events.insert(id);
    let out = with(&selection);
    assert_eq!(patterns(&out).len(), 1);
    assert_eq!(patterns(&out)[0].1, 30_720);
    assert_eq!(starts(&out), SIX);
}

#[test]
fn make_reference_refuses_a_looped_pattern_it_would_cut() {
    let (d, id) = beat(LoopCount::Count(2));
    // The last one holds the first pass and would lose the second.
    for (from, to) in [(Q, 2 * BAR), (0, 30_720), (0, BAR)] {
        let why = refusal(&d, make_reference(from, to));
        assert!(why.contains(UNLOOP_TO_SPLIT), "{from}..{to}: {why}");
    }
    let whole = undoable(&d, make_reference(0, 2 * BAR));
    assert_eq!(patterns(&whole), []);
    assert_eq!(
        whole.event(id).unwrap().0.pattern(),
        d.event(id).unwrap().0.pattern()
    );
    assert_eq!(starts(&whole), starts(&d));
    // Until the next region, which starts at bar 3.
    let fill = region(0, BAR, LoopCount::Fill, three());
    let d = insert(&song(), vec![fill, region(2 * BAR, BAR, ONCE, three())]);
    let why = refusal(&d, make_reference(0, BAR));
    assert!(why.contains(r#"Unloop "Beat" first."#), "{why}");
    let whole = undoable(&d, make_reference(0, 2 * BAR));
    assert_eq!(patterns(&whole).len(), 1);
    assert_eq!(starts(&whole), starts(&d));
}

#[test]
fn flattening_a_reference_writes_its_hits() {
    let (d, id) = beat(ONCE);
    // A channel on the region is not a hit's: it does not play there.
    let set = EventCmd::SetGroupChannel {
        events: vec![id],
        group_channel: Some((0, 5)),
    };
    let d = run(&d, Command::Event(set));
    let d = run(&d, make_reference(0, BAR));
    let reference = events(&d)[0].id;
    let flat = |d: &Document, event| -> Applied {
        apply(d, &Command::Reference(ReferenceCmd::Flatten { event })).unwrap()
    };
    let out = flat(&d, reference);
    assert_eq!(out.report.warnings.last().unwrap(), "Patterns became notes");
    sound(&out.doc);
    assert_eq!(starts(&out.doc), SIX);
    assert_eq!(patterns(&out.doc), []);
    let notes: Vec<_> = events(&out.doc)
        .into_iter()
        .filter(|e| matches!(e.body, EventBody::Note { .. }))
        .collect();
    assert_eq!(notes.len(), 6);
    assert!(notes.iter().all(|n| n.group_channel.is_none()));

    // Without a pattern nothing is said, and a note keeps its channel.
    let mut own = note(0, 60);
    own.group_channel = Some((0, 5));
    let d = run(&insert(&song(), vec![own]), make_reference(0, BAR));
    let out = flat(&d, events(&d)[0].id);
    assert!(
        !out.report
            .warnings
            .contains(&"Patterns became notes".into())
    );
    let gc: Vec<_> = events(&out.doc)
        .iter()
        .filter(|e| matches!(e.body, EventBody::Note { .. }))
        .map(|e| e.group_channel)
        .collect();
    assert_eq!(gc, [Some((0, 5))]);
}

fn add_dest(d: &Document, name: &str) -> Document {
    run(
        d,
        Command::Routing(RoutingCmd::AddDestination {
            name: name.into(),
            default_patch: None,
            kind: DestKind::MidiEndpoint {
                endpoint_ref: name.into(),
                group: 0,
                channel: 3,
            },
        }),
    )
}

fn remove_dest(dest: u64, replacement: Option<u64>) -> Command {
    Command::Routing(RoutingCmd::RemoveDestination {
        dest: DestId(dest),
        replacement: replacement.map(DestId),
    })
}

fn row_dests(d: &Document) -> Vec<Option<DestId>> {
    let e = &events(d)[0];
    e.pattern().unwrap().rows.iter().map(|r| r.dest).collect()
}

/// A pattern whose rows play `(note, destination)`, in a song with two
/// destinations.
fn routed(rows: &[(u8, Option<u64>)]) -> Document {
    let rows = rows
        .iter()
        .enumerate()
        .map(|(i, (note, dest))| {
            let mut r = row(*note, StepSize::Sixteenth, "x..");
            r.id = StepRowId(i as u64);
            r.dest = dest.map(DestId);
            r
        })
        .collect();
    let d = add_dest(&add_dest(&song(), "A"), "B");
    insert(&d, vec![region(0, BAR, ONCE, rows)])
}

#[test]
fn a_destination_a_row_uses_needs_a_replacement() {
    let d = routed(&[(36, Some(0)), (38, None), (40, Some(1))]);
    let mut h = History::new(d.clone());
    let refused = h.execute(&remove_dest(0, None), &ViewFilter::default());
    let users = vec![AnyId::Event(events(&d)[0].id)];
    assert_eq!(refused, Err(ModelError::InUse { users }));
    assert_eq!(h.doc(), &d);
    let b = Some(DestId(1));
    let replaced = undoable(&d, remove_dest(0, Some(1)));
    assert_eq!(row_dests(&replaced), [b, None, b]);
    assert_eq!(starts(&replaced), starts(&d));
}

#[test]
fn a_replacement_never_makes_two_equal_rows() {
    let d = routed(&[(36, Some(0)), (36, None), (36, Some(1))]);
    assert!(refusal(&d, remove_dest(0, Some(1))).contains(EQUAL_ROWS));
}

#[test]
fn moving_a_drum_row_does_not_copy_a_pattern() {
    // A region of notes loops until the pattern, so a split's new track
    // needs something there that stops the loop.
    let d = insert(
        &song(),
        vec![note(0, 60), region(2 * BAR, BAR, ONCE, three())],
    );
    let hits = events(&d)[0].region.unwrap();
    let looped = RegionCmd::SetLoop {
        regions: vec![hits],
        loop_count: LoopCount::Fill,
    };
    let d = run(&d, Command::Region(looped));
    let add = LaneCmd::Add {
        seq: SeqId(0),
        name: "Two".into(),
        index: None,
    };
    let d = run(&d, Command::Lane(add));
    let mark = DrumCmd::MarkDrumLane {
        seq: SeqId(0),
        lane: LaneId(0),
        drum: true,
    };
    let d = run(&d, Command::Drum(mark));
    let before = played(&d);
    assert_eq!(before.len(), 8);
    let (seq, lane, row) = (SeqId(0), LaneId(0), DrumRowId(0));
    let apart = undoable(
        &d,
        Command::Drum(DrumCmd::SplitRowToLane { seq, lane, row }),
    );
    assert_eq!(played(&apart), before);
    let to_lane = LaneId(1);
    let moved = undoable(
        &d,
        Command::Drum(DrumCmd::MoveRowToLane {
            seq,
            lane,
            row,
            to_lane,
        }),
    );
    for out in [apart, moved] {
        assert_eq!(patterns(&out), patterns(&d));
        let lanes = &out.sequence(seq).unwrap().lanes;
        let elsewhere = lanes
            .iter()
            .filter(|l| l.id != lane)
            .flat_map(|l| events_on(&out, l.id))
            .filter(|e| e.pattern().is_some())
            .count();
        assert_eq!(elsewhere, 0);
        assert_eq!(starts(&out).iter().filter(|t| **t >= 2 * BAR).count(), 6);
    }
}

fn rows_of(d: &Document, id: EventId) -> Vec<u8> {
    let e = d.event(id).unwrap().0;
    e.pattern().unwrap().rows.iter().map(|r| r.note).collect()
}

fn nudge(events: Vec<EventId>, semitones: i8) -> Command {
    Command::Event(EventCmd::Nudge {
        events,
        ticks: Tick(0),
        semitones,
    })
}

fn duplicate(events: Vec<EventId>, semitones: i8) -> Command {
    Command::Event(EventCmd::Duplicate {
        events,
        ticks: Tick(BAR),
        semitones,
    })
}

/// A pattern with rows on `notes`, the last one muted.
fn rows_on(notes: &[u8]) -> (Document, EventId) {
    let mut rows: Vec<StepRow> = notes
        .iter()
        .map(|n| row(*n, StepSize::Sixteenth, "x.."))
        .collect();
    rows.last_mut().unwrap().mute = true;
    let d = insert(&song(), vec![region(0, BAR, ONCE, rows)]);
    let id = events(&d)[0].id;
    (d, id)
}

#[test]
fn nudge_and_duplicate_move_the_notes_of_all_rows() {
    let (d, id) = rows_on(&[36, 38]);
    let up = undoable(&d, nudge(vec![id], 5));
    assert_eq!(rows_of(&up, id), [41, 43]);
    assert_eq!(run(&d, nudge(vec![id], 0)), d);
    let two = undoable(&d, duplicate(vec![id], -12));
    let copy = events(&two)[1].id;
    assert_eq!(rows_of(&two, id), [36, 38]);
    assert_eq!(rows_of(&two, copy), [24, 26]);
    // Pitches stop at the ends.
    let (d, id) = rows_on(&[126, 60]);
    assert_eq!(rows_of(&undoable(&d, nudge(vec![id], 12)), id), [127, 72]);
}

#[test]
fn two_rows_never_end_on_one_note() {
    let (d, id) = rows_on(&[126, 127]);
    let d = insert(&d, vec![note(4 * BAR, 60)]);
    let other = events(&d).last().unwrap().id;
    for c in [nudge(vec![other, id], 1), duplicate(vec![other, id], 1)] {
        assert!(refusal(&d, c).contains(EQUAL_ROWS));
    }
    // One note on two destinations is two rows still.
    let d = routed(&[(126, Some(0)), (126, Some(1))]);
    let id = events(&d)[0].id;
    assert_eq!(rows_of(&undoable(&d, nudge(vec![id], 5)), id), [127, 127]);
}

#[test]
fn note_edits_leave_patterns_and_say_so() {
    let says = "Patterns were left as they are. Convert them to notes to change them.";
    assert_eq!(PATTERNS_LEFT, says);
    let (d, id) = beat(ONCE);
    let d = insert(&d, vec![region(BAR, BAR, ONCE, three()), note(4 * BAR, 60)]);
    let second = events(&d)[1].id;
    let n = events(&d)
        .iter()
        .find(|e| matches!(e.body, EventBody::Note { .. }))
        .unwrap()
        .id;
    let edits = |events: Vec<EventId>| {
        [
            EventCmd::TransposeInScale {
                events: events.clone(),
                steps: 1,
                root: 0,
                mask: 0b1010_1011_0101,
            },
            EventCmd::SetPitch {
                events: events.clone(),
                pitch: 72,
            },
            EventCmd::SetVelocity {
                events: events.clone(),
                velocity: 9,
            },
            EventCmd::SetDuration {
                events: events.clone(),
                duration: Tick(100),
            },
            EventCmd::Resize {
                events,
                delta: Tick(100),
            },
        ]
        .map(Command::Event)
    };
    for c in edits(vec![id, n, second]) {
        let out = apply(&d, &c).unwrap();
        assert_eq!(out.report.warnings, [PATTERNS_LEFT], "{c:?}");
        assert_eq!(patterns(&out.doc), patterns(&d));
        assert_ne!(events(&out.doc), events(&d), "the note changed");
    }
    for c in edits(vec![id, second]) {
        assert!(refusal(&d, c).contains(PATTERNS_LEFT));
    }
    for c in edits(vec![n]) {
        assert_eq!(apply(&d, &c).unwrap().report.warnings, Vec::<String>::new());
    }
}

#[test]
fn a_modify_leaves_patterns_and_says_so_when_it_would_change_them() {
    let (d, id) = beat(ONCE);
    let d = insert(&d, vec![note(4 * BAR, 60)]);
    let n = events(&d)
        .iter()
        .find(|e| matches!(e.body, EventBody::Note { .. }))
        .unwrap()
        .id;
    let modify = |chosen: &[EventId], m: Modify| {
        let selection = Selection {
            events: chosen.iter().copied().collect(),
            ..Selection::default()
        };
        let c = Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(m),
            to_copy: false,
        };
        let ctx = Context {
            selection: &selection,
            filter: &ViewFilter::default(),
        };
        apply_in(&d, ctx, &c)
    };
    let map = |from| Modify::NoteMap {
        map: vec![(from, 50), (60, 62)],
    };
    // Row 36 plays notes these would change.
    let shift = Modify::Move { delta: Tick(100) };
    for m in [shift, map(36), Modify::Velocity(ValueOp::Set(9))] {
        let out = modify(&[id, n], m.clone()).unwrap();
        assert_eq!(out.report.warnings, [PATTERNS_LEFT], "{m:?}");
        assert_eq!(patterns(&out.doc), patterns(&d));
        assert_ne!(events(&out.doc), events(&d), "the note changed");
        let why = modify(&[id], m).unwrap_err().to_string();
        assert!(why.contains(PATTERNS_LEFT));
    }
    // These would not.
    for m in [map(37), Modify::ControllerValue(ValueOp::Set(9))] {
        assert_eq!(
            modify(&[id, n], m.clone()).unwrap().report.warnings,
            [""; 0]
        );
        assert_eq!(modify(&[id], m).unwrap().doc, d);
    }
    // A change no note takes is refused as itself.
    let (num, den, anchor) = (1, 0, Tick(0));
    let bad = Modify::ScaleTime { num, den, anchor };
    let why = modify(&[id], bad).unwrap_err().to_string();
    assert!(why.contains("scale_time"), "{why}");
    // Delete takes the region, as before.
    let gone = modify(&[id], Modify::Delete).unwrap();
    assert!(gone.report.warnings.is_empty());
    assert_eq!(patterns(&gone.doc), []);
}

/// `d` with a second track that plays one short note at `tick`.
fn with_second_track(d: &Document, tick: i64) -> Document {
    let add = LaneCmd::Add {
        seq: SeqId(0),
        name: "Two".into(),
        index: None,
    };
    let insert = EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(1),
        events: vec![note(tick, 72)],
    };
    run(&run(d, Command::Lane(add)), Command::Event(insert))
}

/// `d` with the region under the note at `tick` looping until the next one.
fn loop_notes(d: &Document, tick: i64) -> Document {
    let owner = events(d)
        .iter()
        .find(|e| e.tick == Tick(tick) && e.region.is_some())
        .and_then(|e| e.region)
        .unwrap();
    run(
        d,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![owner],
            loop_count: LoopCount::Fill,
        }),
    )
}

/// What Make Reference says when it would move the stop of "Loop".
const MOVED_STOP: &str = r#"Unloop "Loop" first. This edit would change how long it plays."#;

#[test]
fn make_reference_never_moves_the_stop_of_a_loop() {
    // The refusal names the loop, which may lie outside the range.
    let refused = |d: &Document, from: i64, to: i64| {
        let looped = events(d).into_iter().find(|e| {
            let EventBody::MidiRegion { loop_count, .. } = e.body else {
                return false;
            };
            loop_count == LoopCount::Fill
        });
        let rename = RegionCmd::SetName {
            region: looped.unwrap().id,
            name: Some("Loop".into()),
        };
        let d = run(d, Command::Region(rename));
        let why = refusal(&d, make_reference(from * BAR, to * BAR));
        assert!(why.contains(MOVED_STOP), "{from}..{to}: {why}");
    };
    let kept = |d: &Document, from: i64, to: i64| {
        let out = undoable(d, make_reference(from * BAR, to * BAR));
        assert!(has_reference(&out));
        assert_eq!(played(&out), played(d), "{from}..{to}");
    };
    // Alone, it plays once; a longer range would repeat it.
    let (alone, _) = beat(LoopCount::Fill);
    refused(&alone, 0, 4);
    kept(&alone, 0, 1);
    // The song's end stops it.
    let ends = with_second_track(&alone, BAR);
    refused(&ends, 0, 4);
    kept(&ends, 0, 2);
    // The region that stops it would go into the reference.
    let fill = region(0, BAR, LoopCount::Fill, three());
    let d = insert(&song(), vec![fill, region(2 * BAR, 2 * BAR, ONCE, three())]);
    refused(&d, 2, 3);
    refused(&d, 2, 4);
    kept(&d, 3, 4);
    // So it is for a loop of notes that a pattern stops.
    let next = region(2 * BAR, 2 * BAR, ONCE, three());
    let d = loop_notes(&insert(&song(), vec![note(0, 60), next]), 0);
    refused(&d, 2, 3);
    refused(&d, 2, 4);
    kept(&d, 3, 4);
    // A piece of a cut pattern would stop the loop of notes it covers.
    let over = insert(&song(), vec![note(BAR, 60)]);
    let over = insert(&over, vec![region(0, 8 * BAR, ONCE, three())]);
    refused(&loop_notes(&over, BAR), 4, 5);
}

#[test]
fn make_reference_leaves_loops_of_notes_as_they_were() {
    // Its next region goes into the reference, and it runs on.
    let d = insert(&song(), vec![note(0, 60), note(8 * BAR, 62)]);
    let d = loop_notes(&d, 0);
    let out = undoable(&d, make_reference(8 * BAR, 9 * BAR));
    assert!(has_reference(&out));
}

#[test]
fn flattening_a_silent_pattern_says_so_too() {
    let (d, _) = rows_on(&[36]);
    assert_eq!(played(&d), []);
    let d = run(&d, make_reference(0, BAR));
    let event = events(&d)[0].id;
    let flat = |d: &Document, event| {
        let c = Command::Reference(ReferenceCmd::Flatten { event });
        apply(d, &c).unwrap().report.warnings
    };
    assert!(flat(&d, event).contains(&"Patterns became notes".into()));
    // One reference deeper as well.
    let d = run(&d, make_reference(0, BAR));
    let outer = events(&d)[0].id;
    assert_ne!(outer, event);
    assert!(flat(&d, outer).contains(&"Patterns became notes".into()));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Wherever the cuts fall, in the middle of a swung step or a roll too.
    #[test]
    fn any_cut_plays_the_same(
        phase in -BAR..BAR,
        swing in 50u8..=75,
        repeats in 1u8..=8,
        a in 1..2 * BAR,
        b in 1..2 * BAR,
        sizes in prop::collection::vec(0usize..8, 1..4),
    ) {
        let rows = sizes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut r = row(36 + i as u8, StepSize::ALL[*s], "x.xx.");
                r.steps[2].repeats = repeats;
                r
            })
            .collect();
        let mut spec = region(0, 2 * BAR, ONCE, rows);
        if let EventBody::MidiRegion { pattern: Some(p), .. } = &mut spec.body {
            let p = Arc::make_mut(p);
            p.phase = Tick(phase);
            p.swing = swing;
        }
        let d = insert(&song(), vec![spec]);
        let id = events(&d)[0].id;
        prop_assert_eq!(played(&run(&d, split(id, a))), played(&d));
        let (lo, hi) = (a.min(b), a.max(b));
        if lo < hi {
            let out = run(&d, make_reference(lo, hi));
            prop_assert!(has_reference(&out));
            prop_assert_eq!(played(&out), played(&d));
        }
    }

    /// Make Reference beside or over a loop plays the same or is refused.
    #[test]
    fn a_reference_plays_the_same_or_is_refused(
        notes in any::<bool>(),
        next in 4..16i64,
        length in 1..9i64,
        second in prop::option::of(0..32i64),
        a in 0..24i64,
        more in 1..24i64,
    ) {
        let next = region(next * Q, length * Q, ONCE, three());
        let d = if notes {
            loop_notes(&insert(&song(), vec![note(0, 60), next]), 0)
        } else {
            insert(&song(), vec![region(0, BAR, LoopCount::Fill, three()), next])
        };
        let d = match second {
            Some(beat) => with_second_track(&d, beat * Q),
            None => d,
        };
        match apply(&d, &make_reference(a * Q, (a + more) * Q)) {
            Ok(out) => prop_assert_eq!(played(&out.doc), played(&d)),
            Err(why) => {
                let why = why.to_string();
                prop_assert!(why.contains(UNLOOP_TO_SPLIT) || why.contains("Unloop \""), "{}", why);
            }
        }
    }
}
