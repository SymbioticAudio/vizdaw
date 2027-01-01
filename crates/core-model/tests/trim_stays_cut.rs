//! What a trim cut stays cut (owner, 2026-12-30): when a MIDI region's
//! window grows, by its edge, by an edited note or by Join, the notes the
//! old window hid do not come back and the ones it cut keep the length they
//! were heard with. The events being edited, and the region, grow. A trim
//! alone removes nothing.

use core_model::command::{
    Command, DrumCmd, EventCmd, LaneCmd, NOTES_HIDDEN, PasteEvent, PasteTrack, RegionCmd,
    SequenceCmd, apply,
};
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
use std::collections::BTreeSet;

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
    // Its own region cut it to a bar, and so it moves.
    assert_eq!(ev(&after, ids[0]).region, Some(a));
    assert_eq!(
        (win(&after, a), win(&after, b)),
        ((0, 2 * BAR), (4 * BAR, 5 * BAR))
    );
    assert_eq!(
        notes(&after),
        [(Q, 62, Q), (2 * Q, 60, 2 * Q), (3 * Q, 72, 4 * Q)]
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

// MARK: what is heard is the note (fix round 1)

fn mv(events: &[EventId], delta: i64) -> Command {
    Command::Event(EventCmd::Move {
        events: events.to_vec(),
        delta: Tick(delta),
        to_lane: None,
    })
}

fn nudge(events: &[EventId], ticks: i64, semitones: i8) -> Command {
    Command::Event(EventCmd::Nudge {
        events: events.to_vec(),
        ticks: Tick(ticks),
        semitones,
    })
}

fn replace(event: EventId, spec: EventSpec) -> Command {
    Command::Event(EventCmd::Replace { event, spec })
}

fn modify(d: &Document, events: &[EventId], m: Modify) -> core_model::error::Result<Document> {
    let mut h = History::new(d.clone());
    let mut selection = Selection::default();
    selection.lanes.insert((S, L0));
    selection.events.extend(events.iter().copied());
    h.set_selection(selection);
    h.execute(
        &Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(m),
            to_copy: false,
        },
        &ViewFilter::default(),
    )?;
    Ok(h.doc().clone())
}

fn quantized(d: &Document, strength: u8) -> Document {
    run(
        d,
        Command::Lane(LaneCmd::SetPlayQuantize {
            seq: S,
            lane: L0,
            quantize: Some(QuantizeSpec::grid(Tick(Q), strength)),
        }),
    )
}

fn warnings(d: &Document, c: Command) -> Vec<String> {
    apply(d, &c).unwrap().report.warnings
}

/// `d` with a second track.
fn second_track(d: &Document) -> (Document, LaneId) {
    let d = run(
        d,
        Command::Lane(LaneCmd::Add {
            seq: S,
            name: "Two".into(),
            index: None,
        }),
    );
    let lane = d.sequence(S).unwrap().lanes[1].id;
    (d, lane)
}

#[test]
fn a_cut_note_moved_keeps_its_heard_length() {
    let (d, r, [held, _, hidden]) = trimmed();
    let early = 2 * Q - E;
    for c in [
        mv(&[held], -E),
        nudge(&[held], -E, 0),
        // The start typed in the List, with the length as stored or as shown.
        replace(held, note(early, 60, 4 * Q)),
        replace(held, note(early, 60, 2 * Q)),
    ] {
        let after = run(&d, c.clone());
        assert_eq!(notes(&after), [(Q, 62, Q), (early, 60, 2 * Q)], "{c:?}");
        assert_eq!(win(&after, r), (0, BAR), "{c:?}");
        assert_eq!(ev(&after, hidden), ev(&d, hidden), "{c:?}");
    }
    // Later, the heard note passes the end: the region grows for it.
    let after = run(&d, mv(&[held], Q));
    assert_eq!(notes(&after), [(Q, 62, Q), (3 * Q, 60, 2 * Q)]);
    assert_eq!(win(&after, r), (0, 2 * BAR));
    assert!(after.event(hidden).is_err());
}

#[test]
fn a_cut_note_moved_to_another_track_keeps_its_heard_length() {
    let (d, r, [held, _, hidden]) = trimmed();
    let (d, two) = second_track(&d);
    for delta in [0, BAR] {
        let after = run(
            &d,
            Command::Event(EventCmd::Move {
                events: vec![held, hidden],
                delta: Tick(delta),
                to_lane: Some((S, two)),
            }),
        );
        assert_eq!(notes(&after), [(Q, 62, Q), (2 * Q + delta, 60, 2 * Q)]);
        assert_eq!(after.locate(hidden).unwrap().lane, L0);
        assert_eq!(
            (win(&after, r), ev(&after, hidden)),
            ((0, BAR), ev(&d, hidden))
        );
    }
}

#[test]
fn a_region_moved_carries_its_notes_as_they_are() {
    let (d, r, ids) = trimmed();
    let after = run(&d, mv(&[r], BAR));
    for id in ids {
        assert_eq!(ev(&after, id).body, ev(&d, id).body);
        assert_eq!(ev(&after, id).tick, ev(&d, id).tick + Tick(BAR));
    }
}

#[test]
fn a_resize_starts_from_the_heard_length() {
    let (d, r, [held, short, hidden]) = trimmed();
    let after = run(&d, resize(&[held], -Q));
    assert_eq!(notes(&after), [(Q, 62, Q), (2 * Q, 60, Q)]);
    assert_eq!(
        (win(&after, r), ev(&after, hidden)),
        ((0, BAR), ev(&d, hidden))
    );
    let after = run(&d, resize(&[held], Q));
    assert_eq!(notes(&after), [(Q, 62, Q), (2 * Q, 60, 3 * Q)]);
    // The region chosen, for its notes.
    let after = run(&d, resize(&[r], -E));
    assert_eq!(notes(&after), [(Q, 62, Q - E), (2 * Q, 60, 2 * Q - E)]);
    assert_eq!(ev(&after, hidden), ev(&d, hidden));
    // One of several.
    let after = run(&d, resize(&[held, short], Q));
    assert_eq!(notes(&after), [(Q, 62, 2 * Q), (2 * Q, 60, 3 * Q)]);
    assert_eq!(win(&after, r), (0, 2 * BAR));
}

#[test]
fn hidden_notes_among_the_edited_ones_are_left_alone() {
    let (d, r, ids) = trimmed();
    let [_, _, hidden] = ids;
    let after = run(&d, mv(&ids, -E));
    assert_eq!(notes(&after), [(Q - E, 62, Q), (2 * Q - E, 60, 2 * Q)]);
    assert_eq!(
        (win(&after, r), ev(&after, hidden)),
        ((0, BAR), ev(&d, hidden))
    );
    // The region grows for the note heard: the hidden one is not exempt.
    let after = run(&d, resize(&ids, E));
    assert_eq!(notes(&after), [(Q, 62, Q + E), (2 * Q, 60, 2 * Q + E)]);
    assert_eq!(win(&after, r), (0, 2 * BAR));
    assert!(after.event(hidden).is_err());
    // Picked by hand for a Modify.
    let after = modify(&d, &ids, Modify::Move { delta: Tick(-E) }).unwrap();
    assert_eq!(notes(&after), [(Q - E, 62, Q), (2 * Q - E, 60, 2 * Q)]);
    assert_eq!(ev(&after, hidden), ev(&d, hidden));
}

#[test]
fn only_hidden_notes_are_refused_and_change_nothing() {
    let (d, _, [_, _, hidden]) = trimmed();
    let (d, two) = second_track(&d);
    let events = vec![hidden];
    for c in [
        mv(&[hidden], -BAR),
        Command::Event(EventCmd::Move {
            events: events.clone(),
            delta: Tick(0),
            to_lane: Some((S, two)),
        }),
        nudge(&[hidden], 0, 1),
        resize(&[hidden], Q),
        replace(hidden, note(0, 64, Q)),
        Command::Event(EventCmd::Duplicate {
            events: events.clone(),
            ticks: Tick(Q),
            semitones: 0,
        }),
        Command::Event(EventCmd::SetPitch {
            events: events.clone(),
            pitch: 1,
        }),
        Command::Event(EventCmd::SetDuration {
            events: events.clone(),
            duration: Tick(Q),
        }),
        Command::Event(EventCmd::SetMute { events, mute: true }),
    ] {
        let mut h = History::new(d.clone());
        let e = h.execute(&c, &ViewFilter::default()).unwrap_err();
        assert_eq!(e.to_string(), format!("invalid: {NOTES_HIDDEN}"), "{c:?}");
        assert_eq!((h.doc(), h.undo_depth()), (&d, 0), "{c:?}");
    }
    assert_eq!(NOTES_HIDDEN, "These notes are hidden by the region's edge.");
    let e = modify(&d, &[hidden], quantize()).unwrap_err();
    assert_eq!(e.to_string(), format!("invalid: {NOTES_HIDDEN}"));
    // Delete still takes them.
    let after = run(
        &d,
        Command::Event(EventCmd::Delete {
            events: vec![hidden],
        }),
    );
    assert!(after.event(hidden).is_err());
    assert!(
        modify(&d, &[hidden], Modify::Delete)
            .unwrap()
            .event(hidden)
            .is_err()
    );
}

/// A Modify that changes lengths works from what is heard.
#[test]
fn a_modify_of_a_cut_note_works_from_its_heard_length() {
    let (d, r, [held, _, hidden]) = trimmed();
    let half = Modify::ScaleTime {
        num: 1,
        den: 2,
        anchor: Tick(2 * Q),
    };
    let after = modify(&d, &[held], half).unwrap();
    assert_eq!(notes(&after), [(Q, 62, Q), (2 * Q, 60, Q)]);
    assert_eq!(
        (win(&after, r), ev(&after, hidden)),
        ((0, BAR), ev(&d, hidden))
    );
}

/// Only the events edited are exempt from the cut, not what moves with its
/// own region.
#[test]
fn a_region_edited_beside_a_note_keeps_its_own_cuts() {
    let (d, r, _) = with_region(
        &song(),
        (2 * Q, BAR),
        vec![note(3 * Q, 60, 4 * Q), note(BAR + 2 * Q, 64, Q)],
    );
    let (d, _, other) = with_region(&d, (0, 2 * BAR), vec![note(3 * Q, 72, 4 * Q)]);
    // Two bars on, the note lands in the region that moved and grows it.
    let after = run(&d, mv(&[r, other[0]], 2 * BAR));
    assert_eq!(ev(&after, other[0]).region, Some(r));
    assert_eq!(win(&after, r), (2 * BAR + 2 * Q, 4 * BAR));
    let at = 2 * BAR + 3 * Q;
    assert_eq!(notes(&after), [(at, 60, Q), (at, 72, 4 * Q)]);
}

/// As above, pasted.
#[test]
fn a_region_pasted_with_a_loose_note_keeps_its_own_cuts() {
    let paste = |key, owner, spec| PasteEvent { key, owner, spec };
    let after = run(
        &song(),
        Command::Event(EventCmd::Paste {
            seq: S,
            tracks: vec![PasteTrack {
                lane: L0,
                events: vec![
                    paste(
                        1,
                        None,
                        EventSpec::new(Tick(0), EventBody::midi_region(Tick(BAR))),
                    ),
                    paste(2, Some(1), note(2 * Q, 60, 4 * Q)),
                    paste(3, Some(1), note(BAR + 2 * Q, 64, Q)),
                    paste(4, None, note(3 * Q, 72, 3 * Q)),
                ],
            }],
        }),
    );
    assert_eq!(notes(&after), [(2 * Q, 60, 2 * Q), (3 * Q, 72, 3 * Q)]);
}

/// With play quantize a move that changes nothing heard grows nothing.
#[test]
fn a_move_nobody_hears_neither_grows_nor_removes() {
    let (d, r, ids) = with_region(
        &quantized(&song(), 100),
        (0, BAR),
        vec![note(2 * Q + 200, 60, 4 * Q), note(BAR + 2 * Q, 64, Q)],
    );
    assert_eq!(notes(&d), [(2 * Q, 60, 2 * Q)]);
    let half = Modify::Quantize(Quantize::Grid {
        grid: Tick(Q),
        strength: 50,
    });
    for after in [
        modify(&d, &ids[..1], half).unwrap(),
        run(&d, mv(&ids[..1], -100)),
        run(&d, mv(&ids[..1], 100)),
    ] {
        assert_eq!(notes(&after), notes(&d));
        assert_eq!(win(&after, r), (0, BAR));
        assert_eq!(ev(&after, ids[1]), ev(&d, ids[1]));
    }
}

/// The points past the cut stay out of a copy of the note.
#[test]
fn a_duplicate_of_a_cut_note_has_no_points_past_the_cut() {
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
    let (d, _, ids) = with_region(&song(), (0, BAR), vec![spec]);
    let a = apply(
        &d,
        &Command::Event(EventCmd::Duplicate {
            events: ids,
            ticks: Tick(4 * BAR),
            semitones: 0,
        }),
    )
    .unwrap();
    let copy = a
        .doc
        .all_events()
        .find(|(_, e)| e.tick == Tick(4 * BAR + 2 * Q))
        .unwrap()
        .1
        .clone();
    let EventBody::Note { per_note, .. } = copy.body else {
        panic!()
    };
    assert_eq!(per_note.iter().map(|p| p.offset.0).collect::<Vec<_>>(), [Q]);
}

#[test]
fn a_growth_says_once_how_many_hidden_notes_it_removed() {
    let (d, r, [held, short, _]) = trimmed();
    let one = ["1 note hidden by the trim was removed."];
    assert_eq!(warnings(&d, trim(r, (0, 2 * BAR))), one);
    assert_eq!(warnings(&d, resize(&[short, held], 4 * Q)), one);
    assert_eq!(warnings(&d, trim(r, (0, 2 * Q))), [""; 0]);
    assert_eq!(warnings(&d, resize(&[held], -Q)), [""; 0]);
    // Both edges, and a controller, which is no note.
    let (d, r, _) = with_region(
        &song(),
        (BAR, 2 * BAR),
        vec![note(0, 50, Q), cc(Q, 1), note(2 * BAR, 51, Q)],
    );
    assert_eq!(
        warnings(&d, trim(r, (0, 3 * BAR))),
        ["2 notes hidden by the trim were removed."]
    );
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

    /// After any one edit of picked notes, cut and hidden ones among them,
    /// the notes not picked are heard as before, a hidden one stays out of
    /// it, and a move keeps the lengths heard.
    #[test]
    fn an_edit_never_changes_the_notes_it_does_not_name(
        x in events(), y in events(), a in 0i64..60, la in 1i64..20, b in 0i64..60, lb in 1i64..20,
        kind in 0u8..9, by in -40i64..40, quant: bool,
        picks in proptest::collection::vec(0usize..28, 1..5),
    ) {
        let (d, r, mut ids) = build(&x, 1, quant);
        let d = run(&d, trim(r, (a * E, (a + la) * E)));
        let specs = y.iter().enumerate()
            .map(|(i, (_, t, len))| note(t * E, 80 + u8::try_from(i).unwrap(), len * E)).collect();
        let (d, r2, more) = with_region(&d, (b * E, (b + lb) * E), specs);
        let (d, two) = second_track(&d);
        ids.extend(more);
        let picked: Vec<EventId> = picks.iter().filter_map(|i| ids.get(*i)).copied()
            .filter(|id| matches!(ev(&d, *id).body, EventBody::Note { .. }))
            .collect();
        prop_assume!(!picked.is_empty());
        let by = by * E;
        let events = picked.clone();
        let after = match kind {
            0 => apply(&d, &mv(&picked, by)).map(|a| a.doc),
            1 => apply(&d, &nudge(&picked, by, 1)).map(|a| a.doc),
            2 => apply(&d, &resize(&picked, by)).map(|a| a.doc),
            3 => apply(&d, &Command::Event(EventCmd::Move {
                events, delta: Tick(by), to_lane: Some((S, two)),
            })).map(|a| a.doc),
            4 => apply(&d, &Command::Event(EventCmd::Duplicate {
                events, ticks: Tick(by), semitones: 0,
            })).map(|a| a.doc),
            5 => {
                let mut e = ev(&d, picked[0]).spec();
                e.tick = e.tick + Tick(by);
                apply(&d, &replace(picked[0], e)).map(|a| a.doc)
            }
            6 => modify(&d, &picked, quantize()),
            7 => modify(&d, &picked, Modify::Move { delta: Tick(by) }),
            _ => modify(&d, &picked, Modify::ScaleTime { num: 3, den: 2, anchor: Tick(0) }),
        };
        let plays: BTreeSet<EventId> = heard(&d).iter().map(|e| e.2).collect();
        let Ok(after) = after else {
            // Nothing but hidden ones (the first alone is replaced).
            let named = if kind == 5 { &picked[..1] } else { &picked[..] };
            prop_assert!(named.iter().all(|id| !plays.contains(id)));
            return Ok(());
        };
        prop_assert!(core_model::rules::validate(&after).is_empty());
        // With play quantize a note may play past the old end, whole; a new
        // end less than a beat on can fall inside it and cut it.
        let clips = |r| (1..Q).contains(&(win(&after, r).1 - win(&d, r).1));
        if quant && (clips(r) || clips(r2)) {
            return Ok(());
        }
        let old: BTreeSet<EventId> = d.all_events().map(|(_, e)| e.id).collect();
        let others = |d: &Document| -> Vec<_> {
            heard(d).into_iter()
                .filter(|e| old.contains(&e.2) && !(picked.contains(&e.2) && plays.contains(&e.2)))
                .collect()
        };
        prop_assert_eq!(others(&after), others(&d));
        if !quant && matches!(kind, 0 | 1 | 3 | 5 | 7) {
            let len = |d: &Document, id: EventId| -> Vec<i64> {
                flatten(d, S, None, &ViewFilter::default()).unwrap()
                    .filter(|n| n.path.last().unwrap().event == id)
                    .filter_map(|n| match n.body {
                        EventBody::Note { duration, .. } => Some(duration.0),
                        _ => None,
                    }).collect()
            };
            for id in &picked {
                // An end that can't grow (a region is there) may cut it.
                let (was, now) = (len(&d, *id), len(&after, *id));
                prop_assert!(now.iter().sum::<i64>() <= was.iter().sum::<i64>(), "{was:?} {now:?}");
            }
        }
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
