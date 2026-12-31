//! What a trim cut stays cut (owner, 2026-12-30): when a MIDI region's
//! window grows, by its edge, by an edited note or by Join, the notes the
//! old window hid do not come back and the ones it cut keep the length they
//! were heard with. The events being edited, and the region, grow. A trim
//! alone removes nothing.

use core_model::command::{Command, DrumCmd, EventCmd, LaneCmd, RegionCmd, SequenceCmd, apply};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{Event, EventBody, EventSpec, LoopCount, PerNoteCtl, PerNoteKind};
use core_model::history::History;
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::lane::QuantizeSpec;
use core_model::midi_region::window;
use core_model::modify::{Modify, Quantize};
use core_model::query::flatten;
use core_model::rule::{Rule, SelectMode};
use core_model::selection::{Selection, ViewFilter};
use core_model::time::{PPQ, Tick};
use proptest::prelude::*;

const Q: i64 = PPQ;
const BAR: i64 = 4 * Q;
const S: SeqId = SeqId(0);
const L0: LaneId = LaneId(0);

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

fn song() -> Document {
    run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
}

fn note(tick: i64, pitch: u8, dur: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 0x8000, Tick(dur)))
}

fn cc(tick: i64, value: u32) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::Cc { index: 64, value })
}

fn bend(tick: i64, value: u32) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::PitchBend { value })
}

/// `d` with a region `[a, b)` owning `events` (placed as they are, inside
/// the window or not). The region's id, then the events'.
fn with_region(
    d: &Document,
    (a, b): (i64, i64),
    events: Vec<EventSpec>,
) -> (Document, EventId, Vec<EventId>) {
    let mut repr = DocumentRepr::from(d.clone());
    let region = EventId(repr.counters.event);
    let lane = &mut repr.sequences[0].lanes[0];
    let active = lane.active_take;
    let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
    let r = EventSpec::new(Tick(a), EventBody::midi_region(Tick(b - a))).with_id(region);
    take.events.insert(r.key(), r);
    let mut ids = Vec::new();
    for (i, spec) in events.into_iter().enumerate() {
        let id = EventId(region.0 + 1 + i as u64);
        let mut e = spec.with_id(id);
        e.region = Some(region);
        take.events.insert(e.key(), e);
        ids.push(id);
    }
    repr.counters.event = region.0 + 1 + ids.len() as u64;
    (Document::from_parts(repr).unwrap(), region, ids)
}

fn trim(region: EventId, (a, b): (i64, i64)) -> Command {
    Command::Region(RegionCmd::Trim {
        region,
        start: Tick(a),
        length: Tick(b - a),
    })
}

fn resize(events: &[EventId], delta: i64) -> Command {
    Command::Event(EventCmd::Resize {
        events: events.to_vec(),
        delta: Tick(delta),
    })
}

fn ev(d: &Document, id: EventId) -> Event {
    d.event(id).unwrap().0.clone()
}

fn win(d: &Document, id: EventId) -> (i64, i64) {
    let (a, b) = window(&ev(d, id)).unwrap();
    (a.0, b.0)
}

/// Everything that plays: tick, the body as heard, the source event.
fn heard(d: &Document) -> Vec<(i64, String, EventId)> {
    let mut out: Vec<_> = flatten(d, S, None, &ViewFilter::default())
        .unwrap()
        .map(|r| {
            let id = r.path.last().unwrap().event;
            (r.tick.0, format!("{:?}", r.body), id)
        })
        .collect();
    out.sort();
    out
}

/// The notes that play: `(tick, pitch, duration)`.
fn notes(d: &Document) -> Vec<(i64, u8, i64)> {
    let mut out: Vec<_> = flatten(d, S, None, &ViewFilter::default())
        .unwrap()
        .filter_map(|r| match r.body {
            EventBody::Note {
                pitch, duration, ..
            } => Some((r.tick.0, pitch, duration.0)),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// Two bars trimmed to one: a held note (60) from beat 3 the end cuts, a
/// short note (62) on beat 2, and a note (64) in bar 2 it hides.
fn trimmed() -> (Document, EventId, [EventId; 3]) {
    let (d, r, ids) = with_region(
        &song(),
        (0, 2 * BAR),
        vec![
            note(2 * Q, 60, 4 * Q),
            note(Q, 62, Q),
            note(BAR + 2 * Q, 64, Q),
        ],
    );
    let d = run(&d, trim(r, (0, BAR)));
    assert_eq!(notes(&d), [(Q, 62, Q), (2 * Q, 60, 2 * Q)]);
    (d, r, [ids[0], ids[1], ids[2]])
}

#[test]
fn extending_by_the_handle_brings_nothing_back() {
    let (d, r, [held, short, hidden]) = trimmed();
    let mut h = History::new(d.clone());
    h.execute(&trim(r, (0, 2 * BAR)), &ViewFilter::default())
        .unwrap();
    let after = h.doc().clone();
    assert_eq!(win(&after, r), (0, 2 * BAR), "the region grew");
    assert_eq!(heard(&after), heard(&d), "and plays what it played");
    assert_eq!(
        ev(&after, held).body,
        EventBody::note(60, 0x8000, Tick(2 * Q))
    );
    assert_eq!(ev(&after, short), ev(&d, short));
    assert!(after.event(hidden).is_err());
    // One Undo brings everything back, and Redo takes it again.
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
    h.redo().unwrap();
    assert_eq!(h.doc(), &after);
}

#[test]
fn dragging_a_note_longer_grows_only_that_note_and_the_region() {
    let (d, r, [_, short, _]) = trimmed();
    let mut h = History::new(d.clone());
    h.execute(&resize(&[short], 4 * Q), &ViewFilter::default())
        .unwrap();
    let after = h.doc().clone();
    assert_eq!(win(&after, r), (0, 2 * BAR));
    assert_eq!(notes(&after), [(Q, 62, 5 * Q), (2 * Q, 60, 2 * Q)]);
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
}

#[test]
fn a_trim_alone_removes_nothing() {
    let (d, r, ids) = trimmed();
    assert_eq!(
        ev(&d, ids[0]).body,
        EventBody::note(60, 0x8000, Tick(4 * Q))
    );
    assert!(d.event(ids[2]).is_ok());
    // Further in, and the same window again.
    let c = run(&d, trim(r, (Q, BAR - Q)));
    let c = run(&c, trim(r, (Q, BAR - Q)));
    assert_eq!(ev(&c, ids[0]), ev(&d, ids[0]));
    assert_eq!(ev(&c, ids[1]), ev(&d, ids[1]));
    assert!(c.event(ids[2]).is_ok());
}

/// Only the edge that moves out makes its cut real.
#[test]
fn growing_one_edge_leaves_what_the_other_hides() {
    let (d, r, ids) = with_region(
        &song(),
        (BAR, 2 * BAR),
        vec![
            note(Q, 50, 6 * Q),
            note(BAR + Q, 60, 6 * Q),
            note(2 * BAR + Q, 70, Q),
        ],
    );
    let right = run(&d, trim(r, (BAR, 3 * BAR)));
    assert_eq!(heard(&right), heard(&d));
    assert!(right.event(ids[0]).is_ok() && right.event(ids[2]).is_err());
    // A note that starts before the region is silent, also where it would
    // reach into it: growing to the left keeps it so.
    let left = run(&d, trim(r, (0, 2 * BAR)));
    assert_eq!(heard(&left), heard(&d));
    assert!(left.event(ids[0]).is_err());
    assert_eq!(ev(&left, ids[1]), ev(&d, ids[1]), "the end did not move");
    assert!(left.event(ids[2]).is_ok());
}

/// A drag rewinds before each step, so only where it ends counts.
#[test]
fn a_drag_out_and_back_in_loses_nothing() {
    let (d, r, [_, short, _]) = trimmed();
    for (steps, last) in [
        (
            vec![trim(r, (0, 3 * BAR)), trim(r, (0, 2 * Q))],
            trim(r, (0, 3 * Q)),
        ),
        (
            vec![resize(&[short], 20 * Q), resize(&[short], 4 * Q)],
            resize(&[short], Q),
        ),
    ] {
        let mut h = History::new(d.clone());
        h.begin("Drag").unwrap();
        for c in &steps {
            h.execute(c, &ViewFilter::default()).unwrap();
            // As the session's `edit_gesture` does.
            h.abort().unwrap();
            h.begin("Drag").unwrap();
        }
        h.execute(&last, &ViewFilter::default()).unwrap();
        h.commit().unwrap();
        assert_eq!(h.doc(), &run(&d, last));
        assert_eq!(h.doc().all_events().count(), d.all_events().count());
    }
}

#[test]
fn hidden_controllers_stay_away_and_the_sound_at_the_edge_is_the_same() {
    // The pedal goes down and the wheel up inside; their ends are hidden.
    let (d, r, ids) = with_region(
        &song(),
        (0, BAR),
        vec![
            note(0, 60, Q),
            cc(Q, 0xFFFF_FFFF),
            bend(2 * Q, 0xC000_0000),
            cc(BAR + Q, 0),
            bend(BAR + Q, 0x8000_0000),
        ],
    );
    let after = run(&d, trim(r, (0, 2 * BAR)));
    assert_eq!(heard(&after), heard(&d));
    assert!(after.event(ids[3]).is_err() && after.event(ids[4]).is_err());
}

#[test]
fn per_note_points_past_the_cut_go_with_it() {
    let mut spec = note(2 * Q, 60, 4 * Q);
    if let EventBody::Note { per_note, .. } = &mut spec.body {
        *per_note = [Q, 3 * Q]
            .iter()
            .map(|o| PerNoteCtl {
                kind: PerNoteKind::PitchBend,
                offset: Tick(*o),
                value: 0x9000_0000,
            })
            .collect();
    }
    let (d, r, ids) = with_region(&song(), (0, BAR), vec![spec]);
    let after = run(&d, trim(r, (0, 2 * BAR)));
    assert_eq!(heard(&after), heard(&d));
    let EventBody::Note { per_note, .. } = ev(&after, ids[0]).body else {
        panic!()
    };
    assert_eq!(per_note.len(), 1);
}

#[test]
fn a_looped_region_grows_without_what_its_passes_hid() {
    let (d, r, _) = trimmed();
    let d = run(
        &d,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![r],
            loop_count: LoopCount::Count(2),
        }),
    );
    let after = run(&d, trim(r, (0, 2 * BAR)));
    assert_eq!(
        notes(&after),
        [
            (Q, 62, Q),
            (2 * Q, 60, 2 * Q),
            (2 * BAR + Q, 62, Q),
            (2 * BAR + 2 * Q, 60, 2 * Q)
        ]
    );
}

/// With play quantize the end cuts the note as it plays, not as it is
/// written.
#[test]
fn the_cut_is_the_one_heard_with_play_quantize() {
    let q = Command::Lane(LaneCmd::SetPlayQuantize {
        seq: S,
        lane: L0,
        quantize: Some(QuantizeSpec::grid(Tick(Q), 100)),
    });
    let d = run(&song(), q);
    // One plays late, one early, and one only crosses the end as it plays.
    let (d, r, _) = with_region(
        &d,
        (0, BAR),
        vec![
            note(2 * Q - 100, 60, 4 * Q),
            note(Q + 100, 62, 4 * Q),
            note(3 * Q - 100, 64, Q + 50),
        ],
    );
    let after = run(&d, trim(r, (0, 2 * BAR)));
    assert_eq!(notes(&after), notes(&d));
}

#[test]
fn a_note_moved_into_another_region_grows_it_without_its_hidden_notes() {
    let (d, a, _) = trimmed();
    let (d, b, ids) = with_region(&d, (4 * BAR, 5 * BAR), vec![note(4 * BAR, 72, 6 * Q)]);
    assert_eq!(win(&d, a), (0, BAR));
    let after = run(
        &d,
        Command::Event(EventCmd::Move {
            events: vec![ids[0]],
            delta: Tick(-4 * BAR + 3 * Q),
            to_lane: None,
        }),
    );
    assert_eq!(ev(&after, ids[0]).region, Some(a));
    assert_eq!(
        (win(&after, a), win(&after, b)),
        ((0, 3 * BAR), (4 * BAR, 5 * BAR))
    );
    assert_eq!(
        notes(&after),
        [(Q, 62, Q), (2 * Q, 60, 2 * Q), (3 * Q, 72, 6 * Q)]
    );
}

#[test]
fn several_notes_edited_at_once_all_grow_and_the_rest_stay_cut() {
    let (d, r, ids) = with_region(
        &song(),
        (0, BAR),
        vec![
            note(0, 60, Q),
            note(Q, 61, Q),
            note(2 * Q, 62, 4 * Q),
            note(5 * Q, 63, Q),
        ],
    );
    let after = run(&d, resize(&ids[..2], 9 * Q));
    assert_eq!(win(&after, r), (0, 3 * BAR));
    assert_eq!(
        notes(&after),
        [(0, 60, 10 * Q), (Q, 61, 10 * Q), (2 * Q, 62, 2 * Q)]
    );
    // Moved out before the start: the start's hidden notes stay away too.
    let (d, r, ids) = with_region(
        &song(),
        (BAR, 2 * BAR),
        vec![note(BAR, 60, Q), note(2 * Q, 61, Q)],
    );
    let after = run(
        &d,
        Command::Event(EventCmd::Nudge {
            events: vec![ids[0]],
            ticks: Tick(-Q),
            semitones: 0,
        }),
    );
    assert_eq!(win(&after, r), (0, 2 * BAR));
    assert_eq!(notes(&after), [(3 * Q, 60, Q)]);
}

/// A region's length typed in the List grows it as its edge does.
#[test]
fn a_region_replaced_with_a_longer_one_brings_nothing_back() {
    let (d, r, _) = trimmed();
    let after = run(
        &d,
        Command::Event(EventCmd::Replace {
            event: r,
            spec: EventSpec::new(Tick(0), EventBody::midi_region(Tick(2 * BAR))),
        }),
    );
    assert_eq!(win(&after, r), (0, 2 * BAR));
    assert_eq!(heard(&after), heard(&d));
}

#[test]
fn a_split_piece_grown_again_brings_nothing_back() {
    let (d, r, _) = trimmed();
    let split = run(
        &d,
        Command::Region(RegionCmd::Split {
            regions: vec![r],
            at: Tick(3 * Q),
        }),
    );
    let right = split
        .all_events()
        .filter(|(_, e)| window(e).is_some_and(|w| w.0 == Tick(3 * Q)))
        .map(|(_, e)| e.id)
        .next()
        .unwrap();
    let grown = run(&split, trim(right, (0, 3 * BAR)));
    assert_eq!(heard(&grown), heard(&split));
    let left = run(&split, trim(r, (0, 3 * BAR)));
    assert_eq!(heard(&left), heard(&split));
}

/// Copies of a region hide what it hides; growing the copy, too, brings
/// nothing back.
#[test]
fn a_copied_region_grown_brings_nothing_back() {
    let (d, r, _) = trimmed();
    let a = apply(
        &d,
        &Command::Region(RegionCmd::Copy {
            regions: vec![r],
            delta: Tick(4 * BAR),
            to_lane: None,
        }),
    )
    .unwrap();
    let copy = a
        .doc
        .all_events()
        .filter(|(_, e)| window(e).is_some_and(|w| w.0 == Tick(4 * BAR)))
        .map(|(_, e)| e.id)
        .next()
        .unwrap();
    let grown = run(&a.doc, trim(copy, (4 * BAR, 6 * BAR)));
    assert_eq!(heard(&grown), heard(&a.doc));
}

/// The copy of a cut note sounds as the note does.
#[test]
fn a_duplicate_of_a_cut_note_keeps_the_cut() {
    let (d, _, [held, ..]) = trimmed();
    let after = run(
        &d,
        Command::Event(EventCmd::Duplicate {
            events: vec![held],
            ticks: Tick(BAR),
            semitones: 0,
        }),
    );
    assert_eq!(
        notes(&after),
        [(Q, 62, Q), (2 * Q, 60, 2 * Q), (BAR + 2 * Q, 60, 2 * Q)]
    );
}

fn quantize() -> Modify {
    Modify::Quantize(Quantize::Grid {
        grid: Tick(Q),
        strength: 100,
    })
}

/// A track quantized as a whole, by hand or by rule: a cut note stays cut
/// and a hidden one hidden.
#[test]
fn quantizing_a_track_brings_nothing_back() {
    let (d, r, ids) = with_region(
        &song(),
        (0, BAR),
        vec![
            note(2 * Q + 100, 60, 4 * Q),
            note(BAR + Q + 100, 64, Q),
            note(-Q + 100, 65, Q),
        ],
    );
    let whole = Command::ModifyNotes {
        seq: S,
        lanes: vec![L0],
        range: None,
        modify: quantize(),
    };
    let by_rule = Command::SelectAndModify {
        rule: Some(Rule::All(Vec::new())),
        mode: SelectMode::Select,
        modify: Some(quantize()),
        to_copy: false,
    };
    let mut selection = Selection::default();
    selection.lanes.insert((S, L0));
    for c in [whole, by_rule] {
        let mut h = History::new(d.clone());
        h.set_selection(selection.clone());
        h.execute(&c, &ViewFilter::default()).unwrap();
        let after = h.doc();
        assert_eq!(notes(after), [(2 * Q, 60, 2 * Q - 100)], "{c:?}");
        assert_eq!(win(after, r), (0, BAR), "{c:?}");
        assert_eq!(ev(after, ids[1]), ev(&d, ids[1]), "{c:?}");
    }
}

/// Moving a drum row to another track takes the hits that play.
#[test]
fn moving_a_drum_row_brings_nothing_back() {
    let (d, _, _) = with_region(
        &song(),
        (0, BAR),
        vec![note(2 * Q, 38, 4 * Q), note(BAR + Q, 38, Q)],
    );
    let d = run(
        &d,
        Command::Lane(LaneCmd::Add {
            seq: S,
            name: "Two".into(),
            index: None,
        }),
    );
    let to_lane = d.sequence(S).unwrap().lanes[1].id;
    let d = run(
        &d,
        Command::Drum(DrumCmd::MarkDrumLane {
            seq: S,
            lane: L0,
            drum: true,
        }),
    );
    let row = d.lane(S, L0).unwrap().drum.as_ref().unwrap().rows[0].id;
    let after = run(
        &d,
        Command::Drum(DrumCmd::MoveRowToLane {
            seq: S,
            lane: L0,
            row,
            to_lane,
        }),
    );
    assert_eq!(notes(&after), notes(&d));
    assert!(core_model::rules::validate(&after).is_empty());
}

/// Regions up to 16 beats with notes, pedal and wheel moves anywhere
/// around them.
fn events() -> impl Strategy<Value = Vec<(u8, i64, i64)>> {
    proptest::collection::vec((0u8..6, 0i64..80, 1i64..40), 0..14)
}

const E: i64 = Q / 4;

fn build(events: &[(u8, i64, i64)], loops: u32, quant: bool) -> (Document, EventId, Vec<EventId>) {
    // Something far off, so the song's end is never the region's.
    let (mut d, ..) = with_region(&song(), (100 * BAR, 101 * BAR), vec![]);
    if quant {
        d = run(
            &d,
            Command::Lane(LaneCmd::SetPlayQuantize {
                seq: S,
                lane: L0,
                quantize: Some(QuantizeSpec::grid(Tick(Q), 60)),
            }),
        );
    }
    let specs = events
        .iter()
        .enumerate()
        .map(|(i, (kind, t, len))| match kind {
            0 => cc(t * E, u32::try_from(i).unwrap()),
            1 => bend(t * E, u32::try_from(i).unwrap()),
            _ => note(t * E, 40 + u8::try_from(i).unwrap(), len * E),
        })
        .collect();
    let (d, r, ids) = with_region(&d, (0, 80 * E), specs);
    let d = run(
        &d,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![r],
            loop_count: LoopCount::Count(loops),
        }),
    );
    (d, r, ids)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Any region, any trim, any growth by the handle.
    /// (With play quantize a note may play past the old end, whole; a new
    /// end less than a beat on could fall inside it and cut it.)
    #[test]
    fn growing_never_changes_what_plays(
        ev in events(), a in 0i64..60, len in 1i64..20,
        left in 0i64..60, right in 0i64..60, quant: bool,
    ) {
        prop_assume!(!quant || right == 0 || right >= 4);
        let (d, r, _) = build(&ev, 1, quant);
        let (a, b) = (a * E, (a + len) * E);
        let cut = run(&d, trim(r, (a, b)));
        prop_assert_eq!(cut.all_events().count(), d.all_events().count());
        let grown = run(&cut, trim(r, ((a - left * E).max(0), b + right * E)));
        prop_assert_eq!(heard(&grown), heard(&cut));
        prop_assert!(core_model::rules::validate(&grown).is_empty());
    }

    /// The first pass of a loop, however long the pass gets.
    #[test]
    fn a_loops_first_pass_never_changes(
        ev in events(), a in 0i64..60, len in 1i64..20, right in 1i64..60,
    ) {
        let (d, r, _) = build(&ev, 3, false);
        let (a, b) = (a * E, (a + len) * E);
        let first = |d: &Document, to: i64| -> Vec<_> {
            heard(d).into_iter().filter(|e| e.0 < to).collect()
        };
        let cut = run(&d, trim(r, (a, b)));
        let grown = run(&cut, trim(r, (a, b + right * E)));
        prop_assert_eq!(first(&grown, b + right * E), first(&cut, b));
    }

    /// Notes made longer or moved: the others play as before, and nothing
    /// but the edited ones sounds outside the old window.
    #[test]
    fn an_edited_note_grows_alone(
        ev in events(), a in 0i64..60, len in 1i64..20,
        by in -60i64..60, longer: bool, picks in proptest::collection::vec(0usize..14, 1..4),
    ) {
        let (d, r, ids) = build(&ev, 1, false);
        let (a, b) = (a * E, (a + len) * E);
        let cut = run(&d, trim(r, (a, b)));
        let picked: Vec<EventId> = picks.iter().filter_map(|i| ids.get(*i)).copied()
            .filter(|id| {
                let e = self::ev(&cut, *id);
                (a..b).contains(&e.tick.0) && matches!(e.body, EventBody::Note { .. })
            })
            .collect();
        let c = if longer {
            resize(&picked, by.abs() * E)
        } else {
            Command::Event(EventCmd::Move { events: picked.clone(), delta: Tick(by * E), to_lane: None })
        };
        let after = run(&cut, c);
        let others = |d: &Document| -> Vec<_> {
            heard(d).into_iter().filter(|e| !picked.contains(&e.2)).collect()
        };
        prop_assert_eq!(others(&after), others(&cut));
    }

    /// Joining two regions changes nothing that plays.
    #[test]
    fn joining_never_changes_what_plays(
        x in events(), y in events(), a in 0i64..60, la in 1i64..20, b in 0i64..60, lb in 1i64..20,
    ) {
        let (d, r, _) = build(&x, 1, false);
        let d = run(&d, trim(r, (a * E, (a + la) * E)));
        let specs = y.iter().map(|(_, t, len)| note(t * E, 90, len * E)).collect();
        let (d, s, _) = with_region(&d, (b * E, (b + lb) * E), specs);
        let after = run(&d, Command::Region(RegionCmd::Join { regions: vec![r, s] }));
        prop_assert_eq!(heard(&after), heard(&d));
    }
}
