//! MIDI regions shape playback (MIDI regions plan Task 3): a region is a
//! window on the take. Its owned events play only inside it, a note still
//! sounding at its end is cut there, a muted region plays nothing, and a
//! loop repeats the window.

use core_model::command::{Command, LaneCmd, SequenceCmd, apply};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::lane::QuantizeSpec;
use core_model::query::{ResolvedEvent, event_end, flatten, seq_length};
use core_model::selection::ViewFilter;
use core_model::time::{PPQ, Tick};

const Q: i64 = PPQ;

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

/// A song "S" with one empty lane.
fn song() -> Document {
    run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
}

/// `specs` placed on lane 0's active take as they are, loose, with new
/// ids in spec order. This edits the document's parts: an Insert command
/// would apply the drawing rule (Task 4), and these tests set the regions
/// and owners themselves.
fn insert(d: &Document, specs: Vec<EventSpec>) -> (Document, Vec<EventId>) {
    let mut repr = DocumentRepr::from(d.clone());
    let mut ids = Vec::with_capacity(specs.len());
    let lane = &mut repr.sequences[0].lanes[0];
    let active = lane.active_take;
    let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
    for spec in specs {
        let id = EventId(repr.counters.event);
        repr.counters.event += 1;
        let e = spec.with_id(id);
        take.events.insert(e.key(), e);
        ids.push(id);
    }
    (Document::from_parts(repr).unwrap(), ids)
}

/// `d` with `region` made the owner of `events` (this edits the
/// document's parts).
fn own(d: &Document, region: EventId, events: &[EventId]) -> Document {
    let mut repr = DocumentRepr::from(d.clone());
    for s in &mut repr.sequences {
        for lane in s.lanes.iter_mut() {
            for take in lane.takes.iter_mut() {
                let keys: Vec<_> = take
                    .events
                    .values()
                    .filter(|e| events.contains(&e.id))
                    .map(|e| e.key())
                    .collect();
                for k in keys {
                    if let Some(e) = take.events.get_mut(&k) {
                        e.region = Some(region);
                    }
                }
            }
        }
    }
    Document::from_parts(repr).unwrap()
}

fn note(tick: i64, pitch: u8, duration: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 100, Tick(duration)))
}

fn region(tick: i64, length: i64, loop_count: LoopCount) -> EventSpec {
    EventSpec::new(
        Tick(tick),
        EventBody::MidiRegion {
            length: Tick(length),
            name: None,
            loop_count,
            fill_cap: None,
            pattern: None,
        },
    )
}

const ONCE: LoopCount = LoopCount::Count(1);

/// A region spec followed by its notes: inserts both and makes the region
/// the owner of the notes. Returns the region id.
fn with_region(d: &Document, r: EventSpec, notes: Vec<EventSpec>) -> (Document, EventId) {
    let (d, ids) = insert(d, vec![r]);
    let (d, owned) = insert(&d, notes);
    (own(&d, ids[0], &owned), ids[0])
}

fn flat(d: &Document) -> Vec<ResolvedEvent> {
    flatten(d, SeqId(0), None, &ViewFilter::default())
        .unwrap()
        .collect()
}

/// `(tick, pitch, duration)` of every note that plays.
fn notes(d: &Document) -> Vec<(i64, u8, i64)> {
    let out = flat(d);
    assert!(
        out.iter()
            .all(|r| !matches!(r.body, EventBody::MidiRegion { .. })),
        "a region is never a playable event"
    );
    out.into_iter()
        .filter_map(|r| match r.body {
            EventBody::Note {
                pitch, duration, ..
            } => Some((r.tick.0, pitch, duration.0)),
            _ => None,
        })
        .collect()
}

fn set_length(d: &Document, ticks: i64, looped: bool) -> Document {
    run(
        d,
        Command::Lane(LaneCmd::SetLength {
            seq: SeqId(0),
            lane: LaneId(0),
            length: Some(Tick(ticks)),
            looped,
            locked: false,
        }),
    )
}

#[test]
fn hidden_events_are_silent() {
    let (d, _) = with_region(
        &song(),
        region(0, 4 * Q, ONCE),
        vec![note(0, 60, Q), note(5 * Q, 62, Q)],
    );
    assert_eq!(notes(&d), vec![(0, 60, Q)]);
}

#[test]
fn a_note_past_the_end_is_cut() {
    let (d, _) = with_region(
        &song(),
        region(0, 4 * Q, ONCE),
        vec![note(3 * Q, 60, 2 * Q)],
    );
    assert_eq!(notes(&d), vec![(3 * Q, 60, Q)]);
}

#[test]
fn a_muted_region_plays_nothing() {
    let mut muted = region(0, 4 * Q, ONCE);
    muted.mute = true;
    let (d, _) = with_region(&song(), muted, vec![note(0, 60, Q), note(2 * Q, 62, Q)]);
    let (d, _) = insert(&d, vec![note(8 * Q, 64, Q)]);
    assert_eq!(notes(&d), vec![(8 * Q, 64, Q)], "only the loose note plays");
}

#[test]
fn overlapping_regions_both_play() {
    let (d, a) = with_region(
        &song(),
        region(0, 4 * Q, ONCE),
        vec![note(Q, 60, Q), note(3 * Q, 61, Q)],
    );
    let (d, b) = with_region(&d, region(2 * Q, 4 * Q, ONCE), vec![note(3 * Q, 62, Q)]);
    assert_ne!(a, b);
    // An event of the later region before its start stays hidden, even
    // under the earlier region.
    let (d, hidden) = insert(&d, vec![note(Q, 63, Q)]);
    let d = own(&d, b, &hidden);
    assert_eq!(notes(&d), vec![(Q, 60, Q), (3 * Q, 61, Q), (3 * Q, 62, Q)]);
}

#[test]
fn count_three_repeats_three_times() {
    let l = 2 * Q;
    let (d, _) = with_region(
        &song(),
        region(0, l, LoopCount::Count(3)),
        // The second note sounds past the window: each pass cuts it.
        vec![note(0, 60, Q / 2), note(Q, 62, 2 * Q)],
    );
    assert_eq!(
        notes(&d),
        vec![
            (0, 60, Q / 2),
            (Q, 62, Q),
            (l, 60, Q / 2),
            (l + Q, 62, Q),
            (2 * l, 60, Q / 2),
            (2 * l + Q, 62, Q),
        ]
    );
}

#[test]
fn an_until_next_loop_stops_at_the_next_region_and_the_lane_length() {
    let l = 2 * Q;
    let fill = region(0, l, LoopCount::Fill);
    let content = || vec![note(0, 60, Q), note(3 * Q / 2, 62, Q)];
    // Until the next region (at 7 beats): passes at 0, 2, 4 and 6 beats;
    // the last pass is cut where the next region starts.
    let (d, _) = with_region(&song(), fill.clone(), content());
    let (d, _) = with_region(&d, region(7 * Q, Q, ONCE), vec![note(7 * Q, 64, Q)]);
    assert_eq!(
        notes(&d),
        vec![
            (0, 60, Q),
            (3 * Q / 2, 62, Q / 2),
            (l, 60, Q),
            (l + 3 * Q / 2, 62, Q / 2),
            (2 * l, 60, Q),
            (2 * l + 3 * Q / 2, 62, Q / 2),
            (3 * l, 60, Q),
            (7 * Q, 64, Q),
        ]
    );
    // No next region: until the lane's own length (5 beats).
    let (d, _) = with_region(&song(), fill.clone(), content());
    let d = set_length(&d, 5 * Q, false);
    assert_eq!(
        notes(&d),
        vec![
            (0, 60, Q),
            (3 * Q / 2, 62, Q / 2),
            (l, 60, Q),
            (l + 3 * Q / 2, 62, Q / 2),
            (2 * l, 60, Q),
        ]
    );
    // Neither (ruling R15): until the sequence's end, from the other
    // events (a loose note in bar 3 makes it 3 bars, 12 beats).
    let (d, _) = with_region(&song(), fill, content());
    let (d, _) = insert(&d, vec![note(9 * Q, 70, Q)]);
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(12 * Q));
    let starts: Vec<i64> = notes(&d)
        .into_iter()
        .filter(|n| n.1 == 60)
        .map(|n| n.0)
        .collect();
    assert_eq!(starts, vec![0, l, 2 * l, 3 * l, 4 * l, 5 * l]);
}

/// Review Focus 3: the window tests the raw tick, before play quantize and
/// play shift.
#[test]
fn quantize_and_shift_never_hide_a_note_inside_the_window() {
    // Region [0, 3 beats): its last note quantizes forward over the edge
    // (to beat 4) and shifts a beat later. It still plays there.
    let (d, _) = with_region(
        &song(),
        region(0, 3 * Q, ONCE),
        vec![note(3 * Q - 1, 60, Q)],
    );
    // Region [8, 13 beats): a hidden note just past its end quantizes back
    // inside (to beat 12). It stays silent.
    let (d, _) = with_region(
        &d,
        region(8 * Q, 5 * Q, ONCE),
        vec![note(13 * Q + 1, 61, Q)],
    );
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetPlayQuantize {
            seq: SeqId(0),
            lane: LaneId(0),
            quantize: Some(QuantizeSpec {
                grid: Tick(4 * Q),
                strength: 100,
                groove: vec![],
            }),
        }),
    );
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetPlayShift {
            seq: SeqId(0),
            lane: LaneId(0),
            shift: Tick(Q),
        }),
    );
    // The note keeps the one tick it sounds inside its region.
    assert_eq!(notes(&d), vec![(5 * Q, 60, 1)]);
}

#[test]
fn loose_events_play_as_before() {
    let loose = vec![
        note(0, 60, 6 * Q),
        note(10 * Q, 62, Q),
        EventSpec::new(
            Tick(11 * Q),
            EventBody::Cc {
                index: 7,
                value: 90,
            },
        ),
    ];
    let (plain, _) = insert(&song(), loose.clone());
    // A short region elsewhere on the take, owning nothing: the loose
    // events play exactly as they did, even past the region's end.
    let (d, _) = insert(&song(), vec![region(Q, Q, ONCE)]);
    let (d, _) = insert(&d, loose);
    let strip = |v: Vec<ResolvedEvent>| -> Vec<(Tick, EventBody)> {
        v.into_iter().map(|r| (r.tick, r.body)).collect()
    };
    assert_eq!(strip(flat(&d)), strip(flat(&plain)));
    assert_eq!(notes(&d), vec![(0, 60, 6 * Q), (10 * Q, 62, Q)]);
}

#[test]
fn region_length_counts_into_the_sequence_length() {
    let bar = 4 * Q;
    // A region longer than its notes: the sequence runs to its bar line.
    let (d, r) = with_region(&song(), region(0, 6 * Q, ONCE), vec![note(0, 60, Q)]);
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(2 * bar));
    let e = d.event(r).unwrap().0.clone();
    assert_eq!(event_end(&d, SeqId(0), &e).unwrap(), Tick(6 * Q));
    // Count(3) of 3 beats: 9 beats, so 3 bars.
    let (d, r) = with_region(
        &song(),
        region(0, 3 * Q, LoopCount::Count(3)),
        vec![note(0, 60, Q)],
    );
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(3 * bar));
    let e = d.event(r).unwrap().0.clone();
    assert_eq!(event_end(&d, SeqId(0), &e).unwrap(), Tick(9 * Q));
    // Fill ends at the next region's start.
    let (d, r) = with_region(&song(), region(0, Q, LoopCount::Fill), vec![note(0, 60, Q)]);
    let (d, _) = insert(&d, vec![region(10 * Q, Q, ONCE)]);
    let e = d.event(r).unwrap().0.clone();
    assert_eq!(event_end(&d, SeqId(0), &e).unwrap(), Tick(10 * Q));
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(3 * bar));
    // With no next region, at the lane's own length.
    let (d, r) = with_region(&song(), region(0, Q, LoopCount::Fill), vec![note(0, 60, Q)]);
    let d = set_length(&d, 7 * Q, false);
    let e = d.event(r).unwrap().0.clone();
    assert_eq!(event_end(&d, SeqId(0), &e).unwrap(), Tick(7 * Q));
    // With neither, one pass: the sequence end comes from the other
    // events, never from the loop itself (ruling R15).
    let (d, r) = with_region(&song(), region(0, Q, LoopCount::Fill), vec![note(0, 60, Q)]);
    let e = d.event(r).unwrap().0.clone();
    assert_eq!(event_end(&d, SeqId(0), &e).unwrap(), Tick(Q));
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(bar));
}

/// Review fix: an owned event counts into the sequence length only up to
/// its region's end, and a hidden one not at all, so a fill loop never
/// takes its end from the region's own content (ruling R15).
#[test]
fn owned_events_count_into_the_length_only_inside_their_region() {
    let bar = 4 * Q;
    // A fill region one beat long owning an eight-bar note and a hidden
    // note in bar 10: the sequence stays one bar.
    let (d, _) = with_region(
        &song(),
        region(0, Q, LoopCount::Fill),
        vec![note(0, 60, 8 * bar), note(10 * bar, 62, Q)],
    );
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(bar));
    // Nothing else in the song: the loop has no end, so it plays its
    // first pass only (Task 18 fix round 1, the R15 ruling).
    let starts: Vec<i64> = notes(&d).into_iter().map(|n| n.0).collect();
    assert_eq!(starts, vec![0]);
    // A loose note still counts in full.
    let (d, _) = insert(&d, vec![note(0, 64, 2 * bar)]);
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(2 * bar));
}
