//! Recording over a pattern (step sequencer plan Task 4): what is recorded
//! never goes into a pattern and is never refused because of one, and
//! Replace silences a pattern in its range only.

use core_model::command::{
    Command, EventCmd, LaneCmd, LaneRecord, RecordPass, RecordedContent, SequenceCmd, apply,
};
use core_model::document::Document;
use core_model::event::{Event, EventBody, EventSpec, LoopCount};
use core_model::file::{from_json, to_json};
use core_model::history::History;
use core_model::ids::{EventId, LaneId, SeqId, StepRowId};
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::query::{flatten, seq_length};
use core_model::rules::{MAX_LOOPS, validate};
use core_model::selection::ViewFilter;
use core_model::time::Tick;
use proptest::prelude::*;
use std::sync::Arc;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const ONCE: LoopCount = LoopCount::Count(1);
/// The pattern's note, a recorded one, and one on the second track.
const KICK: u8 = 36;
const NEW: u8 = 90;
const OTHER: u8 = 50;

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

/// A song with an empty track, and a second one.
fn song() -> Document {
    let new = SequenceCmd::New { name: "S".into() };
    let add = LaneCmd::Add {
        seq: SeqId(0),
        name: "B".into(),
        index: None,
    };
    let d = run(&Document::new(), Command::Sequence(new));
    run(&d, Command::Lane(add))
}

/// `x..` in sixteenths.
fn beat(tick: i64, length: i64, loop_count: LoopCount) -> EventSpec {
    let step = |velocity| Step {
        velocity,
        repeats: 1,
    };
    let row = StepRow {
        id: StepRowId(0),
        name: "Kick".into(),
        note: KICK,
        dest: None,
        mute: false,
        size: StepSize::Sixteenth,
        hit_len: 50,
        steps: vec![step(NEW_HIT), step(0), step(0)],
    };
    let pattern = StepPattern {
        phase: Tick(0),
        swing: 50,
        rows: vec![row],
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

fn plain(tick: i64, length: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::midi_region(Tick(length)))
}

fn note(tick: i64, pitch: u8) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 100, Tick(Q / 4)))
}

fn insert(d: &Document, lane: u64, events: Vec<EventSpec>) -> Document {
    let insert = EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(lane),
        events,
    };
    run(d, Command::Event(insert))
}

/// The song with one region on its first track, and that region's ID.
fn with(spec: EventSpec) -> (Document, EventId) {
    let d = insert(&song(), 0, vec![spec]);
    let id = events(&d)[0].id;
    (d, id)
}

fn events(d: &Document) -> Vec<Event> {
    let lane = d.lane(SeqId(0), LaneId(0)).unwrap();
    lane.active().unwrap().events.values().cloned().collect()
}

/// `(start, length, loops, phase)` of the track's patterns.
fn patterns(d: &Document) -> Vec<(i64, i64, LoopCount, i64)> {
    events(d)
        .iter()
        .filter_map(|e| {
            let EventBody::MidiRegion {
                length, loop_count, ..
            } = e.body
            else {
                return None;
            };
            Some((e.tick.0, length.0, loop_count, e.pattern()?.phase.0))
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

/// What `d` plays without what starts in `clear` on the first track, and
/// with `new`.
fn expected(d: &Document, clear: &[(i64, i64)], new: &[i64]) -> Vec<(i64, u8)> {
    let mut out = played(d);
    out.retain(|(t, p)| *p == OTHER || !clear.iter().any(|(a, b)| a <= t && t < b));
    out.extend(new.iter().map(|t| (*t, NEW)));
    out.sort();
    out
}

fn content(window: (i64, i64), notes: &[i64]) -> RecordedContent {
    RecordedContent {
        events: notes.iter().map(|t| note(*t, NEW)).collect(),
        regions: Vec::new(),
        window: Some((Tick(window.0), Tick(window.1))),
    }
}

/// Records on the first track. One Undo gives the song before, and the
/// result is sound and opens again.
fn record(
    d: &Document,
    clear: &[(i64, i64)],
    active: RecordedContent,
    takes: Vec<(String, RecordedContent)>,
) -> Document {
    let lane = LaneRecord {
        seq: SeqId(0),
        lane: LaneId(0),
        clear: clear.iter().map(|(a, b)| (Tick(*a), Tick(*b))).collect(),
        active,
        takes,
    };
    let pass = RecordPass {
        lanes: vec![lane],
        ..RecordPass::default()
    };
    let mut h = History::new(d.clone());
    h.execute(&Command::Record(pass), &ViewFilter::default())
        .unwrap();
    let out = h.doc().clone();
    assert_eq!(validate(&out), Vec::<String>::new());
    assert_eq!(from_json(&to_json(&out).unwrap()).unwrap(), out);
    h.undo().unwrap();
    assert_eq!(h.doc(), d);
    out
}

fn overdub(d: &Document, window: (i64, i64), notes: &[i64]) -> Document {
    record(d, &[], content(window, notes), Vec::new())
}

/// Replace, with nothing played.
fn replace(d: &Document, clear: &[(i64, i64)]) -> Document {
    let window = (clear[0].0, clear[clear.len() - 1].1);
    record(d, clear, content(window, &[]), Vec::new())
}

/// The region of the note recorded at `tick`: `(start, end)`.
fn home_of(d: &Document, tick: i64) -> (i64, i64) {
    let all = events(d);
    let is_it = |e: &&Event| {
        e.tick.0 == tick && matches!(e.body, EventBody::Note { pitch, .. } if pitch == NEW)
    };
    let region = all.iter().find(is_it).unwrap().region.unwrap();
    let home = d.event(region).unwrap().0;
    assert!(home.pattern().is_none() && !home.mute);
    let EventBody::MidiRegion { length, .. } = home.body else {
        panic!("{home:?}");
    };
    (home.tick.0, home.tick.0 + length.0)
}

#[test]
fn an_overdub_gets_its_own_region() {
    let (d, id) = with(beat(0, BAR, ONCE));
    let out = overdub(&d, (Q, 2 * Q), &[Q]);
    assert_eq!(out.event(id).unwrap().0, d.event(id).unwrap().0);
    assert_eq!(home_of(&out, Q), (0, BAR));
    assert_eq!(played(&out), expected(&d, &[], &[Q]));
}

#[test]
fn an_overdub_joins_the_notes_beside_a_pattern() {
    // The pattern starts later, so it would come first.
    let d = insert(&song(), 0, vec![plain(0, 2 * BAR)]);
    let d = insert(&d, 0, vec![beat(BAR, BAR, ONCE)]);
    let out = overdub(&d, (BAR, 2 * BAR), &[BAR + Q]);
    assert_eq!(home_of(&out, BAR + Q), (0, 2 * BAR));
    assert_eq!(events(&out).len(), events(&d).len() + 1);
    assert_eq!(played(&out), expected(&d, &[], &[BAR + Q]));
}

#[test]
fn an_overdub_leaves_muted_and_looped_patterns() {
    let mut muted = beat(0, BAR, ONCE);
    muted.mute = true;
    for spec in [
        muted,
        beat(0, BAR, LoopCount::Count(4)),
        beat(0, BAR, LoopCount::Fill),
    ] {
        let d = insert(&song(), 1, vec![note(3 * BAR, OTHER)]);
        let d = insert(&d, 0, vec![spec]);
        let id = events(&d)[0].id;
        // Over its repeats, then over its first pass.
        for at in [2 * BAR + Q, Q] {
            let out = overdub(&d, (at, at + Q), &[at]);
            assert_eq!(out.event(id).unwrap().0, d.event(id).unwrap().0);
            home_of(&out, at);
            assert_eq!(played(&out), expected(&d, &[], &[at]));
        }
    }
}

#[test]
fn loop_takes_leave_the_pattern_on_its_take() {
    let (d, id) = with(beat(0, BAR, ONCE));
    let takes = vec![
        ("Take 2".into(), content((0, BAR), &[Q])),
        ("Take 3".into(), content((0, BAR), &[2 * Q])),
    ];
    let out = record(&d, &[], RecordedContent::default(), takes);
    assert_eq!(out.event(id).unwrap().0, d.event(id).unwrap().0);
    assert_eq!(home_of(&out, 2 * Q), (0, BAR));
    // The new take plays, as over a region of notes.
    assert_eq!(played(&out), [(2 * Q, NEW)]);
    assert_eq!(out.lane(SeqId(0), LaneId(0)).unwrap().takes.len(), 3);
}

#[test]
fn replace_cuts_the_pattern() {
    let (d, _) = with(beat(0, BAR, ONCE));
    let out = replace(&d, &[(Q, 2 * Q)]);
    assert_eq!(starts(&out), [0, 11_520, 34_560, 46_080, 57_600]);
    let clear = [(Q, 2 * Q)];
    let out = record(&d, &clear, content((Q, 2 * Q), &[Q, Q + 100]), Vec::new());
    assert_eq!(home_of(&out, Q), (0, BAR));
    assert_eq!(played(&out), expected(&d, &clear, &[Q, Q + 100]));
}

#[test]
fn replace_in_one_pass_leaves_the_others() {
    let (d, _) = with(beat(0, BAR, LoopCount::Count(3)));
    let clear = [(76_800, 92_160)];
    let out = replace(&d, &clear);
    assert_eq!(
        patterns(&out),
        [
            (0, BAR, ONCE, 0),
            (61_440, 15_360, ONCE, 0),
            (92_160, 30_720, ONCE, 30_720),
            (122_880, BAR, ONCE, 0),
        ]
    );
    assert_eq!(played(&out), expected(&d, &clear, &[]));
}

#[test]
fn replace_across_passes_makes_one_region_each() {
    let (d, _) = with(beat(0, BAR, LoopCount::Count(3)));
    let clear = [(30_720, 153_600)];
    let out = replace(&d, &clear);
    assert_eq!(
        patterns(&out),
        [(0, 30_720, ONCE, 0), (153_600, 30_720, ONCE, 30_720)]
    );
    assert_eq!(played(&out), expected(&d, &clear, &[]));
}

#[test]
fn replace_in_a_loop_until_the_next_region() {
    let clear = [(76_800, 92_160)];
    // The next region cuts the last pass short, or does not.
    for next in [5 * BAR, 4 * BAR + Q] {
        let (d, _) = with(beat(0, BAR, LoopCount::Fill));
        let d = insert(&d, 0, vec![plain(next, BAR)]);
        let out = replace(&d, &clear);
        assert_eq!(
            patterns(&out),
            [
                (0, BAR, ONCE, 0),
                (61_440, 15_360, ONCE, 0),
                (92_160, 30_720, ONCE, 30_720),
                (122_880, BAR, LoopCount::Fill, 0),
            ]
        );
        assert_eq!(played(&out), expected(&d, &clear, &[]));
    }
}

/// Less than a pass is left: a loop would play over the next region.
#[test]
fn replace_near_the_end_of_a_loop_does_not_play_past_it() {
    let (d, _) = with(beat(0, BAR, LoopCount::Fill));
    let d = insert(&d, 0, vec![plain(2 * BAR + Q, BAR)]);
    let clear = [(76_800, 92_160)];
    let out = replace(&d, &clear);
    assert_eq!(patterns(&out).last(), Some(&(2 * BAR, Q, ONCE, 0)));
    assert_eq!(played(&out), expected(&d, &clear, &[]));
}

/// Two ranges, the second over the region the loop stops at: the loop does
/// not go on where that region was.
#[test]
fn replace_over_the_next_region_does_not_lengthen_the_loop() {
    let (d, _) = with(beat(0, BAR, LoopCount::Fill));
    let d = insert(&d, 0, vec![plain(4 * BAR, BAR)]);
    let d = insert(&d, 0, vec![note(4 * BAR, 60)]);
    let d = insert(&d, 1, vec![note(7 * BAR, OTHER)]);
    let clear = [(76_800, 92_160), (4 * BAR, 5 * BAR)];
    let out = replace(&d, &clear);
    assert_eq!(played(&out), expected(&d, &clear, &[]));
}

/// With no next region the loop ends with the song, which grows no longer.
#[test]
fn replace_in_a_loop_to_the_songs_end() {
    let (d, _) = with(beat(0, 3 * BAR, LoopCount::Fill));
    let d = insert(&d, 1, vec![note(7 * BAR, OTHER)]);
    for clear in [(Q, 2 * Q), (4 * BAR, 5 * BAR), (7 * BAR + Q, 8 * BAR)] {
        let out = replace(&d, &[clear]);
        assert_eq!(played(&out), expected(&d, &[clear], &[]));
        let length = |d| seq_length(d, SeqId(0)).unwrap();
        assert_eq!(length(&out), length(&d));
    }
}

#[test]
fn replace_over_all_of_it_removes_it() {
    for (loops, end) in [(ONCE, BAR), (LoopCount::Count(3), 3 * BAR)] {
        let (d, _) = with(beat(0, BAR, loops));
        assert_eq!(events(&replace(&d, &[(0, end)])), []);
        let out = record(&d, &[(0, end)], content((0, end), &[Q]), Vec::new());
        assert_eq!(patterns(&out), []);
        assert_eq!(played(&out), [(Q, NEW)]);
    }
}

/// The passes inside the range are never made, however many there are.
#[test]
fn replace_over_very_many_passes_is_quick() {
    let (d, _) = with(beat(0, 1, LoopCount::Count(MAX_LOOPS)));
    let out = replace(&d, &[(10, i64::from(MAX_LOOPS) - 10)]);
    assert_eq!(patterns(&out).len(), 2);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Whatever the range, the loop and the pattern's place: every recorded
    /// note is heard, and Replace leaves all that plays outside the range.
    #[test]
    fn recording_loses_nothing(
        at in 0i64..8,
        length in 1i64..24,
        loops in prop_oneof![(1u32..6).prop_map(LoopCount::Count), Just(LoopCount::Fill)],
        next in proptest::option::of(1i64..6),
        from in 0i64..60_000,
        len in 1i64..40_000,
        replaces in any::<bool>(),
    ) {
        let s = at * 3_840;
        let end = s + length * 3_840;
        // The song ends after any range, so a recording does not lengthen
        // a loop that goes on to its end.
        let d = insert(&song(), 1, vec![note(11 * BAR, OTHER)]);
        let mut d = insert(&d, 0, vec![beat(s, length * 3_840, loops)]);
        if let Some(n) = next {
            d = insert(&d, 0, vec![plain((end / BAR + n) * BAR, BAR)]);
        }
        let (a, b) = (from * 7, (from + len) * 7);
        let clear = if replaces { vec![(a, b)] } else { Vec::new() };
        let out = record(&d, &clear, content((a, b), &[a, b - 1]), Vec::new());
        let new = if a == b - 1 { vec![a, a] } else { vec![a, b - 1] };
        let got = played(&out);
        let heard: Vec<i64> = got.iter().filter(|p| p.1 == NEW).map(|p| p.0).collect();
        prop_assert_eq!(heard, new.clone());
        // An overdub may join the next region and pull its start back, which
        // moves where a loop until it stops, also for a loop of notes.
        if replaces || next.is_none() {
            prop_assert_eq!(got, expected(&d, &clear, &new));
        }
    }
}
