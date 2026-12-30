//! Patterns in the song (step sequencer plan Task 2): a region with a
//! pattern plays its rows' hits as notes, and never owns stored ones.

use core_model::command::{
    Command, DrumCmd, EventCmd, LaneCmd, PasteEvent, PasteTrack, ReferenceCmd, RoutingCmd,
    SequenceCmd, apply,
};
use core_model::document::{DestKind, Document, DocumentRepr};
use core_model::event::{Event, EventBody, EventKind, EventSpec, LoopCount};
use core_model::ids::{DestId, EventId, LaneId, SeqId, StepRowId};
use core_model::lane::QuantizeSpec;
use core_model::midi_region::{NOT_A_HOME, owner_at};
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::query::usage::unresolved_events;
use core_model::query::{ResolvedEvent, flatten, seq_length};
use core_model::selection::ViewFilter;
use core_model::sequence::SeqLength;
use core_model::time::Tick;
use std::sync::Arc;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const ONCE: LoopCount = LoopCount::Count(1);

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

fn song() -> Document {
    let new = SequenceCmd::New { name: "S".into() };
    run(&Document::new(), Command::Sequence(new))
}

/// A row of quarters: `x` a new hit, `.` off.
fn row(note: u8, steps: &str) -> StepRow {
    StepRow {
        id: StepRowId(u64::from(note)),
        name: "Kick".into(),
        note,
        dest: None,
        mute: false,
        size: StepSize::Quarter,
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

fn pattern(tick: i64, length: i64, loop_count: LoopCount, rows: Vec<StepRow>) -> EventSpec {
    let pattern = StepPattern {
        phase: Tick(0),
        swing: 50,
        rows,
    };
    let body = EventBody::MidiRegion {
        length: Tick(length),
        name: None,
        loop_count,
        fill_cap: None,
        pattern: Some(Arc::new(pattern)),
    };
    EventSpec::new(Tick(tick), body)
}

fn note(tick: i64, length: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(60, 100, Tick(length)))
}

fn insert_on(d: &Document, seq: u64, specs: Vec<EventSpec>) -> Document {
    let insert = EventCmd::Insert {
        seq: SeqId(seq),
        lane: LaneId(seq),
        events: specs,
    };
    run(d, Command::Event(insert))
}

/// A song with `specs` on its one track.
fn with(specs: Vec<EventSpec>) -> Document {
    insert_on(&song(), 0, specs)
}

/// One pattern of one row.
fn beat(tick: i64, length: i64, loop_count: LoopCount, steps: &str) -> Document {
    with(vec![pattern(
        tick,
        length,
        loop_count,
        vec![row(36, steps)],
    )])
}

fn flat_with(d: &Document, filter: &ViewFilter) -> Vec<ResolvedEvent> {
    flatten(d, SeqId(0), None, filter).unwrap().collect()
}

fn flat(d: &Document) -> Vec<ResolvedEvent> {
    flat_with(d, &ViewFilter::default())
}

fn starts(d: &Document) -> Vec<i64> {
    flat(d).iter().map(|r| r.tick.0).collect()
}

/// `(tick, pitch, length)` of what plays.
fn notes(d: &Document) -> Vec<(i64, u8, i64)> {
    flat(d)
        .into_iter()
        .map(|r| match r.body {
            EventBody::Note {
                pitch, duration, ..
            } => (r.tick.0, pitch, duration.0),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn events(d: &Document) -> Vec<Event> {
    let lane = d.lane(SeqId(0), LaneId(0)).unwrap();
    lane.active().unwrap().events.values().cloned().collect()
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

fn set_length(d: &Document, length: i64, looped: bool) -> Document {
    let cmd = LaneCmd::SetLength {
        seq: SeqId(0),
        lane: LaneId(0),
        length: Some(Tick(length)),
        looped,
        locked: false,
    };
    run(d, Command::Lane(cmd))
}

#[test]
fn a_pattern_plays_at_its_region() {
    let d = beat(BAR, BAR, ONCE, "x...");
    let out = flat(&d);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].tick, Tick(61_440));
    assert_eq!(out[0].body, EventBody::note(36, 51_200, Tick(7_680)));
    assert!(!out[0].own_route);
    // It leads back to the region: the note is not stored.
    let last = out[0].path.last().unwrap();
    assert!(d.event(last.event).unwrap().0.pattern().is_some());
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(2 * BAR));
}

#[test]
fn rows_start_again_on_each_loop() {
    let d = beat(0, BAR, LoopCount::Count(2), "x..");
    assert_eq!(starts(&d), [0, 46_080, 61_440, 107_520]);
}

#[test]
fn a_longer_region_lets_rows_drift() {
    let d = beat(0, 2 * BAR, ONCE, "x..");
    assert_eq!(starts(&d), [0, 46_080, 92_160]);
}

#[test]
fn a_pass_ends_where_its_loop_does() {
    // Until the next region, two quarters into the third pass; the hit
    // that would sound past it is cut.
    let mut long = row(36, "x");
    long.hit_len = 100;
    let next = pattern(2 * BAR + 3 * Q / 2, BAR, ONCE, vec![row(40, "x...")]);
    let d = with(vec![pattern(0, BAR, LoopCount::Fill, vec![long]), next]);
    let got = notes(&d);
    assert_eq!(got.len(), 11);
    assert_eq!(
        got[8..],
        [
            (2 * BAR, 36, Q),
            (2 * BAR + Q, 36, Q / 2),
            (2 * BAR + 3 * Q / 2, 40, Q / 2),
        ]
    );
    // A track shorter than the loops ends them, and its own loop starts
    // the pattern again.
    let d = beat(0, BAR, LoopCount::Count(8), "x...");
    let d = set_length(&d, BAR + 2 * Q, false);
    assert_eq!(starts(&d), [0, BAR]);
    let d = set_length(&d, BAR + 2 * Q, true);
    let d = run(
        &d,
        Command::Sequence(SequenceCmd::SetLength {
            seq: SeqId(0),
            length: SeqLength::Locked(Tick(3 * BAR)),
        }),
    );
    assert_eq!(starts(&d), [0, BAR, BAR + 2 * Q, 2 * BAR + 2 * Q]);
}

#[test]
fn play_quantize_leaves_patterns_alone() {
    let mut off = row(36, "x...");
    off.size = StepSize::SixteenthT;
    let d = with(vec![pattern(0, Q, ONCE, vec![off]), note(BAR + 100, Q)]);
    let before = starts(&d);
    assert_eq!(before, [0, 10_240, BAR + 100]);
    let quantize = LaneCmd::SetPlayQuantize {
        seq: SeqId(0),
        lane: LaneId(0),
        quantize: Some(QuantizeSpec::grid(Tick(Q), 100)),
    };
    let d = run(&d, Command::Lane(quantize));
    assert_eq!(starts(&d), [0, 10_240, BAR]);
}

#[test]
fn the_tracks_nudge_moves_them() {
    let nudge = LaneCmd::SetPlayShift {
        seq: SeqId(0),
        lane: LaneId(0),
        shift: Tick(100),
    };
    let mut full = row(36, "x.x.");
    full.hit_len = 100;
    let d = with(vec![pattern(0, 5 * Q / 2, ONCE, vec![full])]);
    let d = run(&d, Command::Lane(nudge));
    // The region's end moves too.
    assert_eq!(notes(&d), [(100, 36, Q), (2 * Q + 100, 36, Q / 2)]);
}

#[test]
fn muted_rows_and_muted_regions_are_silent() {
    let mut muted = row(36, "xxxx");
    muted.mute = true;
    let mut spec = pattern(0, BAR, ONCE, vec![muted, row(38, ".x..")]);
    assert_eq!(notes(&with(vec![spec.clone()])), [(Q, 38, Q / 2)]);
    spec.mute = true;
    assert_eq!(notes(&with(vec![spec])), []);
}

#[test]
fn a_view_without_notes_hides_hits() {
    let d = beat(0, BAR, ONCE, "x...");
    let mut filter = ViewFilter::default();
    filter.hidden_kinds.insert(EventKind::Note);
    assert_eq!(flat_with(&d, &filter), []);
}

#[test]
fn a_row_plays_its_own_destination() {
    let d = add_dest(&add_dest(&song(), "Track"), "Own");
    let to_first = LaneCmd::SetDest {
        seq: SeqId(0),
        lane: LaneId(0),
        dest: Some(DestId(0)),
    };
    let mut own = row(38, "x...");
    own.dest = Some(DestId(1));
    let rows = vec![row(36, "x..."), own];
    let d = insert_on(&d, 0, vec![pattern(0, BAR, ONCE, rows)]);
    let routes = |d: &Document| -> Vec<_> {
        let out = flat(d);
        out.iter()
            .map(|r| (r.dest, r.group_channel, r.own_route))
            .collect()
    };
    let own = (Some(DestId(1)), Some((0, 3)), true);
    assert_eq!(routes(&d), [(None, None, false), own]);
    // The row without a place to play is reported by its region.
    let region = events(&d)[0].id;
    assert_eq!(unresolved_events(&d), [region]);
    let d = run(&d, Command::Lane(to_first));
    assert_eq!(routes(&d), [(Some(DestId(0)), Some((0, 3)), false), own]);
    assert_eq!(unresolved_events(&d), []);
}

#[test]
fn a_stored_note_says_when_it_names_its_route() {
    let mut channel = note(Q, Q);
    channel.group_channel = Some((0, 5));
    let mut dest = note(2 * Q, Q);
    dest.dest = Some(DestId(0));
    let d = insert_on(&add_dest(&song(), "A"), 0, vec![note(0, Q), channel, dest]);
    let own: Vec<bool> = flat(&d).iter().map(|r| r.own_route).collect();
    assert_eq!(own, [false, true, true]);
}

#[test]
fn a_pattern_in_a_reference_follows_the_use() {
    let new = SequenceCmd::New { name: "Sub".into() };
    let d = run(&song(), Command::Sequence(new));
    let beat = pattern(0, BAR, ONCE, vec![row(36, "x.x.")]);
    let d = insert_on(&d, 1, vec![beat]);
    let d = run(
        &d,
        Command::Reference(ReferenceCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(BAR),
            target: SeqId(1),
            length: Some(Tick(3 * Q)),
            loop_count: LoopCount::Count(2),
            transpose: 5,
        }),
    );
    let at = [BAR, BAR + 2 * Q, BAR + 3 * Q, BAR + 5 * Q];
    let played = |pitch| at.map(|t| (t, pitch, Q / 2));
    assert_eq!(notes(&d), played(41));
    let drum = DrumCmd::MarkDrumLane {
        seq: SeqId(1),
        lane: LaneId(1),
        drum: true,
    };
    assert_eq!(notes(&run(&d, Command::Drum(drum))), played(36));
}

#[test]
fn an_edit_past_the_limits_is_refused() {
    let refusal = |spec: EventSpec| {
        let insert = EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![spec],
        };
        let r = apply(&song(), &Command::Event(insert));
        r.unwrap_err().to_string()
    };
    let mut fast = row(36, "x");
    fast.size = StepSize::ThirtySecondT;
    fast.steps[0].repeats = 8;
    // 20,000 hits, and one more.
    assert_eq!(
        flat(&with(vec![pattern(0, 3_200_000, ONCE, vec![fast.clone()])])).len(),
        20_000
    );
    let said = refusal(pattern(0, 3_200_001, ONCE, vec![fast.clone()]));
    assert!(said.contains("more than 20,000 notes"), "{said}");
    let two = refusal(pattern(
        0,
        BAR,
        ONCE,
        vec![row(36, "x"), {
            let mut same = row(38, "x");
            same.id = StepRowId(36);
            same
        }],
    ));
    assert!(two.contains("steprow36"), "{two}");
    let mut lost = row(36, "x");
    lost.dest = Some(DestId(9));
    let said = refusal(pattern(0, BAR, ONCE, vec![lost]));
    assert!(said.contains("dest9"), "{said}");
}

#[test]
fn loose_notes_never_join_a_pattern() {
    // Under the pattern alone, a note gets a region of its own.
    let d = beat(0, BAR, ONCE, "x...");
    let take = |d: &Document| d.lane(SeqId(0), LaneId(0)).unwrap().takes[0].clone();
    assert_eq!(owner_at(&take(&d), Tick(Q)), None);
    let d = insert_on(&d, 0, vec![note(Q, Q)]);
    let all = events(&d);
    let home = all.iter().find_map(|e| e.region).unwrap();
    assert!(d.event(home).unwrap().0.pattern().is_none());
    assert_eq!(owner_at(&take(&d), Tick(Q)), Some(home));
    // Under a pattern that starts later than a region of notes, the
    // region takes it.
    let d = with(vec![note(0, BAR)]);
    let home = events(&d).iter().find_map(|e| e.region).unwrap();
    let d = insert_on(&d, 0, vec![pattern(Q, BAR, ONCE, vec![row(36, "x")])]);
    assert_eq!(owner_at(&take(&d), Tick(2 * Q)), Some(home));
    let d = insert_on(&d, 0, vec![note(2 * Q, Q)]);
    let owners: Vec<_> = events(&d).iter().filter_map(|e| e.region).collect();
    assert_eq!(owners, [home, home]);
}

#[test]
fn an_insert_into_a_pattern_is_refused() {
    let event = |key, owner, spec| PasteEvent { key, owner, spec };
    let beat = || event(1, None, pattern(0, BAR, ONCE, vec![row(36, "x")]));
    let inside = || event(2, Some(1), note(0, Q));
    // Whichever of the two comes first.
    for events in [vec![beat(), inside()], vec![inside(), beat()]] {
        let tracks = vec![PasteTrack {
            lane: LaneId(0),
            events,
        }];
        let seq = SeqId(0);
        let r = apply(&song(), &Command::Event(EventCmd::Paste { seq, tracks }));
        let said = r.unwrap_err().to_string();
        assert!(said.contains(NOT_A_HOME), "{said}");
    }
    // Nor may a region with notes become a pattern.
    let d = with(vec![note(0, Q)]);
    let home: EventId = events(&d).iter().find_map(|e| e.region).unwrap();
    let r = apply(
        &d,
        &Command::Event(EventCmd::Replace {
            event: home,
            spec: pattern(0, BAR, ONCE, vec![row(36, "x")]),
        }),
    );
    let said = r.unwrap_err().to_string();
    assert!(said.contains(NOT_A_HOME), "{said}");
}

#[test]
fn copies_may_share_row_ids() {
    let d = beat(0, BAR, ONCE, "x...");
    let duplicate = EventCmd::Duplicate {
        events: vec![events(&d)[0].id],
        ticks: Tick(BAR),
        semitones: 0,
    };
    let d = run(&d, Command::Event(duplicate));
    assert_eq!(starts(&d), [0, BAR]);
    let mut repr = DocumentRepr::from(d);
    repr.counters.step_row = 37;
    let d = Document::from_parts(repr).unwrap();
    assert_eq!(core_model::rules::validate(&d), Vec::<String>::new());
}
