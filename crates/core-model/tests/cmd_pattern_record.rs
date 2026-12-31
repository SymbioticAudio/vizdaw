//! Recording over a pattern (step sequencer plan Task 4): what is recorded
//! never goes into a pattern and is never refused because of one, and
//! Replace silences a pattern in its range only.

use core_model::command::{
    Command, EventCmd, LaneCmd, LaneRecord, RecordPass, RecordedContent, SequenceCmd, apply,
};
use core_model::document::{Document, DocumentRepr};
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
    let (d, id) = with(beat(0, BAR, ONCE));
    let out = replace(&d, &[(Q, 2 * Q)]);
    assert_eq!(starts(&out), [0, 11_520, 34_560, 46_080, 57_600]);
    // An editor open on the pattern stays on the first piece.
    assert_eq!(events(&out)[0].id, id);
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

/// The song with these regions on its first track, as they are and with
/// each pattern as a region of the notes it plays. `(region, notes)`.
fn both(regions: &[(EventSpec, Vec<EventSpec>)]) -> [Document; 2] {
    // The song ends after any range, so a recording does not lengthen a
    // loop that goes on to its end.
    let empty = insert(&song(), 1, vec![note(11 * BAR, OTHER)]);
    [false, true].map(|as_notes| {
        let mut d = empty.clone();
        for (region, notes) in regions {
            let mut spec = region.clone();
            let mut notes = notes.clone();
            if as_notes
                && let EventBody::MidiRegion {
                    length, pattern, ..
                } = &mut spec.body
                && let Some(p) = pattern.take()
            {
                notes.extend(p.hits(*length).iter().map(|h| {
                    let body = EventBody::note(KICK, h.velocity, h.length);
                    EventSpec::new(spec.tick + h.at, body)
                }));
            }
            let before = d.clone();
            d = insert(&d, 0, vec![spec]);
            let is_new = |e: &&Event| before.event(e.id).is_err();
            let id = events(&d).iter().find(is_new).unwrap().id;
            d = own(&d, notes, id);
        }
        d
    })
}

/// `d` with `notes` in region `owner`, also where another region lies over
/// it.
fn own(d: &Document, notes: Vec<EventSpec>, owner: EventId) -> Document {
    let mut repr = DocumentRepr::from(d.clone());
    let lane = &mut repr.sequences[0].lanes[0];
    let active = lane.active_take;
    let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
    for spec in notes {
        let mut e = spec.with_id(EventId(repr.counters.event));
        repr.counters.event += 1;
        e.region = Some(owner);
        take.events.insert(e.key(), e);
    }
    Document::from_parts(repr).unwrap()
}

/// A region of notes: one at the start of each of its bars.
fn bars(tick: i64, length: i64, loop_count: LoopCount) -> (EventSpec, Vec<EventSpec>) {
    let mut spec = plain(tick, length);
    if let EventBody::MidiRegion { loop_count: lc, .. } = &mut spec.body {
        *lc = loop_count;
    }
    let notes = (0..(length + BAR - 1) / BAR).map(|b| note(tick + b * BAR, 60));
    (spec, notes.collect())
}

/// Replace of `clear` with `new` played changes nothing outside the range,
/// with the patterns and with their notes.
fn replaces_only(regions: &[(EventSpec, Vec<EventSpec>)], clear: (i64, i64), new: &[i64]) {
    let clear = [clear];
    for (d, form) in both(regions).iter().zip(["pattern", "notes"]) {
        let out = record(d, &clear, content(clear[0], new), Vec::new());
        assert_eq!(played(&out), expected(d, &clear, new), "{form} {new:?}");
    }
}

/// The other loop's piece after the range would be the region the pattern
/// stops at.
#[test]
fn replace_under_another_loop_leaves_the_rest_playing() {
    let regions = [
        (beat(0, BAR, LoopCount::Fill), vec![]),
        bars(0, 2 * BAR, LoopCount::Count(4)),
        bars(8 * BAR, BAR, ONCE),
    ];
    for bar in 0..8 {
        let clear = (bar * BAR, (bar + 1) * BAR);
        replaces_only(&regions, clear, &[clear.0]);
    }
}

/// A loop that ended before what is left of the pattern has no piece there.
#[test]
fn replace_after_another_loop_has_ended_keeps_the_setting() {
    let first = beat(0, BAR, LoopCount::Count(4));
    let d = both(&[
        (first, vec![]),
        (beat(8 * BAR, BAR, LoopCount::Fill), vec![]),
        bars(11 * BAR, BAR, ONCE),
    ]);
    let clear = [(9 * BAR, 10 * BAR)];
    let out = replace(&d[0], &clear);
    assert_eq!(
        patterns(&out),
        [
            (0, BAR, LoopCount::Count(4), 0),
            (8 * BAR, BAR, ONCE, 0),
            (10 * BAR, BAR, LoopCount::Fill, 0),
        ]
    );
    assert_eq!(played(&out), expected(&d[0], &clear, &[]));
}

/// The pattern's pieces would stop the loop that starts later.
#[test]
fn replace_in_a_looped_pattern_leaves_a_later_loop_playing() {
    let regions = [
        (beat(0, BAR, LoopCount::Count(6)), vec![]),
        bars(2 * BAR, 2 * BAR, LoopCount::Fill),
        bars(10 * BAR, BAR, ONCE),
    ];
    replaces_only(&regions, (BAR, 5 * BAR), &[BAR]);
}

/// The next region starts at beat 3. The recording's region, rounded to the
/// bar line before it, would stop the loop there.
#[test]
fn replace_after_a_loop_until_the_next_region_does_not_shorten_it() {
    let regions = [
        (beat(0, BAR, LoopCount::Fill), vec![]),
        bars(BAR + 2 * Q, BAR, ONCE),
    ];
    for start in [2 * Q, 3 * Q] {
        let clear = (BAR + start, 2 * BAR);
        for new in [&[][..], &[BAR + 3 * Q]] {
            replaces_only(&regions, clear, new);
        }
    }
}

/// Replace takes away the region the loop stops at.
#[test]
fn replace_over_the_next_region_leaves_the_loop_where_it_stopped() {
    // The loop's last pass ends at that region, or is cut by it.
    for length in [BAR, 3 * BAR] {
        let regions = [
            (beat(0, length, LoopCount::Fill), vec![]),
            bars(4 * BAR, BAR, ONCE),
        ];
        for new in [&[][..], &[4 * BAR + Q]] {
            replaces_only(&regions, (4 * BAR, 5 * BAR), new);
            replaces_only(&regions, (4 * BAR, 4 * BAR + 2 * Q), new);
        }
    }
}

fn loops() -> impl Strategy<Value = LoopCount> {
    prop_oneof![(1u32..4).prop_map(LoopCount::Count), Just(LoopCount::Fill)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Whatever the range, the loop, the pattern's place and what lies over
    /// it: every recorded note is heard, and Replace leaves all that plays
    /// outside the range.
    #[test]
    fn recording_loses_nothing(
        at in 0i64..8,
        length in 1i64..24,
        lc in loops(),
        // The beat its bar starts at, its length in beats, and its loop.
        over in proptest::option::of((0i64..16, 1i64..12, loops())),
        // In bars after the pattern's first pass, and beats.
        next in proptest::option::of((1i64..5, 0i64..4)),
        from in 0i64..60_000,
        len in 1i64..40_000,
        on_beats in any::<bool>(),
        replaces in any::<bool>(),
    ) {
        let s = at * 3_840;
        let end = s + length * 3_840;
        let mut regions = vec![(beat(s, length * 3_840, lc), vec![])];
        if let Some((at, length, lc)) = over {
            regions.push(bars(at * Q, length * Q, lc));
        }
        if let Some((n, beat)) = next {
            regions.push((plain((end / BAR + n) * BAR + beat * Q, BAR), vec![]));
        }
        let (mut a, mut b) = (from * 7, (from + len) * 7);
        if on_beats {
            (a, b) = (a / Q * Q, (b / Q + 1) * Q);
        }
        let clear = if replaces { vec![(a, b)] } else { Vec::new() };
        let new = [a, b - 1];
        let [mut right, mut right_as_notes] = [false; 2];
        for (d, right) in both(&regions).iter().zip([&mut right, &mut right_as_notes]) {
            let out = record(d, &clear, content((a, b), &new), Vec::new());
            let got = played(&out);
            let heard: Vec<i64> = got.iter().filter(|p| p.1 == NEW).map(|p| p.0).collect();
            prop_assert_eq!(heard, new);
            *right = got == expected(d, &clear, &new);
        }
        let fills = [Some(lc), over.map(|o| o.2)].contains(&Some(LoopCount::Fill));
        let looped_over = over.is_some_and(|o| o.2 != ONCE);
        if replaces && fills && looped_over {
            // Pieces of one loop may stop the other (feature backlog), but
            // not only because it is a pattern.
            prop_assert!(right || !right_as_notes);
        } else if replaces || !fills || (next.is_none() && over.is_none()) {
            prop_assert!(right && right_as_notes, "{right} {right_as_notes}");
        }
        // Else an overdub may join the region a loop stops at and pull its
        // start back, which moves the stop, also for a loop of notes. This
        // exception goes when that is fixed (`region_for`).
    }
}
