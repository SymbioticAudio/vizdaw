//! Recording passes and history groups (plan 5c Task 3; sub-project 5
//! spec §4.7, §6.4, §6.5): `Command::Record` applies a whole pass or
//! nothing, replace clears only MIDI in the recorded range, takes are
//! added with the last made active, and a group turns everything made
//! while recording into one "Record" step.

use core_model::ModelError;
use core_model::command::{
    Command, EventCmd, LaneCmd, LaneRecord, RecordPass, RecordedContent, RecordedMedia,
    RecordedRegion, SequenceCmd, apply,
};
use core_model::document::{Document, DocumentRepr, MediaOrigin};
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::history::History;
use core_model::ids::{AnyId, EventId, LaneId, SeqId};
use core_model::selection::ViewFilter;
use core_model::time::{PPQ, Tick};
use proptest::prelude::*;

const Q: i64 = PPQ;

/// Sequence 0 with lanes 0 and 1; lane 0 holds notes at beats 0, 2 and 4
/// (pitches 60, 62, 64) and a CC at beat 2.
fn doc() -> Document {
    let mut d = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc;
    d = apply(
        &d,
        &Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "B".into(),
            index: None,
        }),
    )
    .unwrap()
    .doc;
    apply(
        &d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![
                EventSpec::new(Tick(0), EventBody::note(60, 30_000, Tick(Q))),
                EventSpec::new(Tick(2 * Q), EventBody::note(62, 30_000, Tick(Q))),
                EventSpec::new(Tick(2 * Q), EventBody::Cc { index: 1, value: 5 }),
                EventSpec::new(Tick(4 * Q), EventBody::note(64, 30_000, Tick(Q))),
            ],
        }),
    )
    .unwrap()
    .doc
}

fn media(frames: u64) -> RecordedMedia {
    RecordedMedia {
        path: "Media/Recorded/B 2026-10-20 120000.caf".into(),
        sample_rate: 48_000,
        channels: 1,
        length_frames: frames,
        content_hash: "ab".repeat(32),
        name: "B 2026-10-20 120000".into(),
        pass: 1,
    }
}

fn lane_record(lane: u64) -> LaneRecord {
    LaneRecord {
        seq: SeqId(0),
        lane: LaneId(lane),
        clear: Vec::new(),
        active: RecordedContent::default(),
        takes: Vec::new(),
    }
}

fn pitches(d: &Document, lane: u64) -> Vec<(i64, u8)> {
    d.lane(SeqId(0), LaneId(lane))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some((e.tick.0 / Q, pitch)),
            _ => None,
        })
        .collect()
}

fn note(beat: i64, pitch: u8) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::note(pitch, 40_000, Tick(Q / 2)))
}

#[test]
fn replace_clears_only_midi_starting_in_the_range() {
    let mut l = lane_record(0);
    l.clear = vec![(Tick(Q), Tick(3 * Q))];
    l.active.events = vec![note(2, 70)];
    let pass = RecordPass {
        automation: Vec::new(),
        lanes: vec![l],
        ..RecordPass::default()
    };
    let d = apply(&doc(), &Command::Record(pass)).unwrap().doc;
    // 62 at beat 2 went, the CC at beat 2 went, 60 and 64 stay.
    assert_eq!(pitches(&d, 0), vec![(0, 60), (2, 70), (4, 64)]);
    let take = d.lane(SeqId(0), LaneId(0)).unwrap().active().unwrap();
    assert!(
        !take
            .events
            .values()
            .any(|e| matches!(e.body, EventBody::Cc { .. }))
    );
}

#[test]
fn overdub_merges_with_what_is_there() {
    let mut l = lane_record(0);
    l.active.events = vec![note(2, 70), note(3, 71)];
    let pass = RecordPass {
        automation: Vec::new(),
        lanes: vec![l],
        ..RecordPass::default()
    };
    let d = apply(&doc(), &Command::Record(pass)).unwrap().doc;
    assert_eq!(
        pitches(&d, 0),
        vec![(0, 60), (2, 62), (2, 70), (3, 71), (4, 64)]
    );
}

#[test]
fn a_pass_adds_its_media_regions_and_takes_and_selects_the_last() {
    let mut l = lane_record(1);
    let region = |offset: u64| RecordedRegion {
        media: 0,
        tick: Tick(0),
        source_offset: offset,
        length: 48_000,
    };
    l.takes = vec![
        (
            "Take 2".into(),
            RecordedContent {
                events: vec![],
                regions: vec![region(1000)],
                window: None,
            },
        ),
        (
            "Take 3".into(),
            RecordedContent {
                events: vec![],
                regions: vec![region(49_000)],
                window: None,
            },
        ),
    ];
    let pass = RecordPass {
        automation: Vec::new(),
        media: vec![media(100_000)],
        lanes: vec![l],
        ..RecordPass::default()
    };
    let a = apply(&doc(), &Command::Record(pass.clone())).unwrap();
    let d = a.doc;
    let item = d.media().values().next().unwrap();
    assert_eq!(item.origin, MediaOrigin::Recorded { pass: 1 });
    assert_eq!(item.content_hash.as_deref(), Some("ab".repeat(32).as_str()));
    let lane = d.lane(SeqId(0), LaneId(1)).unwrap();
    let names: Vec<&str> = lane.takes.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, vec!["Take 1", "Take 2", "Take 3"]);
    assert_eq!(lane.active().unwrap().name, "Take 3");
    let offsets: Vec<u64> = lane
        .takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter_map(|e| match e.body {
            EventBody::AudioRegion {
                media,
                source_offset,
                ..
            } if media == item.id => Some(source_offset),
            _ => None,
        })
        .collect();
    assert_eq!(offsets, vec![1000, 49_000]);
    // The lane had no output: the region gave it the first one ("Audio 1").
    assert!(lane.audio_out.is_some());
    assert_eq!(Command::Record(pass).name(), "Record");
    let gaps = RecordPass {
        automation: Vec::new(),
        with_gaps: true,
        ..RecordPass::default()
    };
    assert_eq!(Command::Record(gaps).name(), "Record (with gaps)");
}

#[test]
fn a_bad_part_refuses_the_whole_pass() {
    let d = doc();
    let mut ok = lane_record(0);
    ok.active.events = vec![note(1, 72)];
    let bad_region = RecordedRegion {
        media: 0,
        tick: Tick(0),
        source_offset: 90_000,
        length: 20_000,
    };
    let mut bad = lane_record(1);
    bad.active.regions = vec![bad_region];
    for pass in [
        // A region past its file's end.
        RecordPass {
            automation: Vec::new(),
            media: vec![media(100_000)],
            lanes: vec![ok.clone(), bad.clone()],
            ..RecordPass::default()
        },
        // A region naming a file the pass does not have.
        RecordPass {
            automation: Vec::new(),
            media: vec![],
            lanes: vec![ok.clone(), bad.clone()],
            ..RecordPass::default()
        },
        // An empty file.
        RecordPass {
            automation: Vec::new(),
            media: vec![media(0)],
            lanes: vec![ok.clone()],
            ..RecordPass::default()
        },
        // A path outside the package.
        RecordPass {
            automation: Vec::new(),
            media: vec![RecordedMedia {
                path: "../x.caf".into(),
                ..media(10)
            }],
            lanes: vec![ok.clone()],
            ..RecordPass::default()
        },
        // An empty clear range, and an unknown lane.
        RecordPass {
            automation: Vec::new(),
            lanes: vec![LaneRecord {
                clear: vec![(Tick(Q), Tick(Q))],
                ..ok.clone()
            }],
            ..RecordPass::default()
        },
        RecordPass {
            automation: Vec::new(),
            lanes: vec![ok.clone(), lane_record(9)],
            ..RecordPass::default()
        },
    ] {
        let mut h = History::new(d.clone());
        assert!(
            h.execute(&Command::Record(pass.clone()), &ViewFilter::default())
                .is_err(),
            "{pass:?}"
        );
        assert_eq!(h.doc(), &d, "nothing applied");
        assert_eq!(h.undo_depth(), 0);
    }
}

#[test]
fn a_group_makes_one_record_step_of_everything_inside_it() {
    let f = ViewFilter::default();
    let d = doc();
    let mut h = History::new(d.clone());
    h.execute(
        &Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(1),
            name: "Before".into(),
        }),
        &f,
    )
    .unwrap();
    h.undo().unwrap();
    // A step undone before recording is not redone into the pass.
    h.begin_group().unwrap();
    assert!(h.in_group());
    assert!(h.redo().is_err());
    assert!(h.peek_redo().is_none());
    assert!(h.begin_group().is_err(), "one group at a time");
    let rename = |name: &str| {
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(0),
            name: name.into(),
        })
    };
    h.execute(&rename("X"), &f).unwrap();
    h.execute(&rename("Y"), &f).unwrap();
    // Steps inside stay undoable and redoable one by one.
    h.undo().unwrap();
    assert_eq!(h.doc().lane(SeqId(0), LaneId(0)).unwrap().name, "X");
    h.redo().unwrap();
    // A drag (transaction) inside the group is fine; the group cannot end
    // while it is open.
    h.begin("Drag").unwrap();
    h.execute(&rename("Z"), &f).unwrap();
    assert!(h.end_group("Record").is_err());
    h.commit().unwrap();
    // Undo never reaches below the group's start.
    let mut l = lane_record(0);
    l.active.events = vec![note(6, 80)];
    h.execute(
        &Command::Record(RecordPass {
            automation: Vec::new(),
            lanes: vec![l],
            ..RecordPass::default()
        }),
        &f,
    )
    .unwrap();
    h.end_group("Record").unwrap();
    assert!(!h.in_group());
    assert_eq!(h.undo_label(), Some("Record"));
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(
        pitches(h.doc(), 0),
        vec![(0, 60), (2, 62), (4, 64), (6, 80)]
    );
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
    h.redo().unwrap();
    assert_eq!(h.doc().lane(SeqId(0), LaneId(0)).unwrap().name, "Z");
    assert!(
        h.redo().is_err(),
        "the rename undone before the pass is gone"
    );
}

#[test]
fn a_group_that_made_nothing_keeps_the_redo_stack() {
    let f = ViewFilter::default();
    let mut h = History::new(doc());
    h.execute(
        &Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "X".into(),
        }),
        &f,
    )
    .unwrap();
    h.undo().unwrap();
    h.begin_group().unwrap();
    assert!(h.undo().is_err(), "nothing of its own to undo");
    h.end_group("Record").unwrap();
    assert_eq!(h.undo_depth(), 0);
    h.redo().unwrap();
    assert_eq!(h.doc().lane(SeqId(0), LaneId(0)).unwrap().name, "X");
    // A group cannot open inside a transaction, nor end without opening.
    h.begin("Drag").unwrap();
    assert!(h.begin_group().is_err());
    h.abort().unwrap();
    assert!(matches!(
        h.end_group("Record"),
        Err(ModelError::Invalid { .. })
    ));
}

#[test]
fn an_aborted_drag_in_a_group_keeps_the_redo_stack_before_it() {
    let f = ViewFilter::default();
    let rename = |name: &str| {
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(0),
            name: name.into(),
        })
    };
    let mut h = History::new(doc());
    h.execute(&rename("Before"), &f).unwrap();
    h.undo().unwrap();
    h.begin_group().unwrap();
    h.begin("Drag").unwrap();
    h.execute(&rename("Drag"), &f).unwrap();
    h.abort().unwrap();
    assert!(h.peek_redo().is_none(), "not reachable inside the group");
    assert!(h.redo().is_err());
    h.end_group("Record").unwrap();
    assert_eq!(h.undo_depth(), 0, "nothing folded");
    assert_eq!(h.redo_label(), Some("Rename Track"));
    h.redo().unwrap();
    assert_eq!(h.doc().lane(SeqId(0), LaneId(0)).unwrap().name, "Before");
}

#[test]
fn a_pass_with_too_many_takes_is_refused_whole() {
    use core_model::command::record::MAX_PASS_TAKES;
    let d = doc();
    let mut l = lane_record(0);
    l.takes = (0..=MAX_PASS_TAKES)
        .map(|i| (format!("Take {}", i + 2), RecordedContent::default()))
        .collect();
    let mut h = History::new(d.clone());
    let pass = RecordPass {
        automation: Vec::new(),
        lanes: vec![l],
        ..RecordPass::default()
    };
    assert!(
        h.execute(&Command::Record(pass), &ViewFilter::default())
            .is_err()
    );
    assert_eq!(h.doc(), &d);
    assert_eq!(h.undo_depth(), 0);
}

#[test]
fn media_paths_are_write_once() {
    let f = ViewFilter::default();
    let with = |paths: &[&str]| RecordPass {
        automation: Vec::new(),
        media: paths
            .iter()
            .map(|p| RecordedMedia {
                path: (*p).into(),
                ..media(10)
            })
            .collect(),
        ..RecordPass::default()
    };
    let mut h = History::new(doc());
    // Repeated inside one pass.
    assert!(
        h.execute(
            &Command::Record(with(&["Media/Recorded/a.caf", "Media/Recorded/a.caf"])),
            &f
        )
        .is_err()
    );
    h.execute(&Command::Record(with(&["Media/Recorded/a.caf"])), &f)
        .unwrap();
    let before = h.doc().clone();
    // Already in the pool.
    assert!(
        h.execute(
            &Command::Record(with(&["Media/Recorded/b.caf", "Media/Recorded/a.caf"])),
            &f
        )
        .is_err()
    );
    assert_eq!(h.doc(), &before);
    assert_eq!(h.undo_depth(), 1);
}

#[test]
fn media_in_an_open_group_stays_referenced() {
    let f = ViewFilter::default();
    let path = "Media/Recorded/B 2026-10-20 120000.caf";
    let pass = RecordPass {
        automation: Vec::new(),
        media: vec![media(10)],
        ..RecordPass::default()
    };
    // Made and undone inside the group.
    let mut h = History::new(doc());
    h.begin_group().unwrap();
    h.execute(&Command::Record(pass.clone()), &f).unwrap();
    h.undo().unwrap();
    assert!(h.referenced_media_anywhere().contains_key(path));
    h.end_group("Record").unwrap();
    // Undone before the group opened.
    let mut h = History::new(doc());
    h.execute(&Command::Record(pass), &f).unwrap();
    h.undo().unwrap();
    h.begin_group().unwrap();
    assert!(h.referenced_media_anywhere().contains_key(path));
}

#[derive(Debug, Clone)]
enum Part {
    Clear(i64, i64),
    Note(i64, u8),
    Region(u64, u64, i64),
    Take(Vec<(i64, u8)>, Vec<(u64, u64)>),
}

fn part() -> impl Strategy<Value = Part> {
    prop_oneof![
        (0i64..8, 1i64..8).prop_map(|(a, n)| Part::Clear(a, a + n)),
        (0i64..8, 0u8..128).prop_map(|(b, p)| Part::Note(b, p)),
        (0u64..80_000, 1u64..20_000, 0i64..8).prop_map(|(o, n, b)| Part::Region(o, n, b)),
        (
            proptest::collection::vec((0i64..8, 0u8..128), 0..4),
            proptest::collection::vec((0u64..90_000, 1u64..10_000), 0..3)
        )
            .prop_map(|(n, r)| Part::Take(n, r)),
    ]
}

fn pass_of(parts: &[(u64, Part)]) -> RecordPass {
    let mut lanes = vec![lane_record(0), lane_record(1)];
    for (lane, p) in parts {
        let Some(l) = lanes.get_mut(*lane as usize % 2) else {
            continue;
        };
        match p {
            Part::Clear(a, b) => l.clear.push((Tick(a * Q), Tick(b * Q))),
            Part::Note(b, p) => l.active.events.push(note(*b, *p)),
            Part::Region(o, n, b) => l.active.regions.push(RecordedRegion {
                media: 0,
                tick: Tick(b * Q),
                source_offset: *o,
                length: *n,
            }),
            Part::Take(notes, regions) => l.takes.push((
                format!("Take {}", l.takes.len() + 2),
                RecordedContent {
                    events: notes.iter().map(|(b, p)| note(*b, *p)).collect(),
                    regions: regions
                        .iter()
                        .map(|(o, n)| RecordedRegion {
                            media: 0,
                            tick: Tick(0),
                            source_offset: *o,
                            length: *n,
                        })
                        .collect(),
                    window: None,
                },
            )),
        }
    }
    RecordPass {
        automation: Vec::new(),
        with_gaps: false,
        media: vec![media(100_000)],
        lanes,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Spec §12.3: applying a pass and undoing it restores the document
    /// exactly; redo brings the same pass back.
    #[test]
    fn record_then_undo_restores_the_document(parts in proptest::collection::vec((0u64..2, part()), 0..12)) {
        let d = doc();
        let mut h = History::new(d.clone());
        h.begin_group().unwrap();
        h.execute(&Command::Record(pass_of(&parts)), &ViewFilter::default()).unwrap();
        h.end_group("Record").unwrap();
        let after = h.doc().clone();
        if after != d {
            prop_assert_eq!(h.undo_depth(), 1);
            h.undo().unwrap();
        }
        prop_assert_eq!(h.doc(), &d);
        if after != d {
            h.redo().unwrap();
        }
        prop_assert_eq!(h.doc(), &after);
        prop_assert!(core_model::rules::validate(&after).is_empty());
    }
}

// --- MIDI regions (MIDI regions plan Task 15): recorded MIDI lands in
// regions. ---

/// One 4/4 bar (the default meter).
const BAR: i64 = 4 * Q;

/// A song "S" with lane 0 and an empty lane 1 ("B").
fn empty_b() -> Document {
    let d = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc;
    apply(
        &d,
        &Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "B".into(),
            index: None,
        }),
    )
    .unwrap()
    .doc
}

/// `d` with `specs` inserted on lane 1's active take; the new ids.
fn put(d: &Document, specs: Vec<EventSpec>) -> (Document, Vec<EventId>) {
    let a = apply(
        d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(1),
            events: specs,
        }),
    )
    .unwrap();
    let ids = a
        .report
        .created
        .iter()
        .filter_map(|id| match id {
            AnyId::Event(e) => Some(*e),
            _ => None,
        })
        .collect();
    (a.doc, ids)
}

/// `d` with `spec` placed on lane 1's active take as it is, owned by
/// `owner` (no command makes a note its region hides).
fn place_owned(d: &Document, spec: EventSpec, owner: EventId) -> (Document, EventId) {
    let mut repr = DocumentRepr::from(d.clone());
    let id = EventId(repr.counters.event);
    repr.counters.event += 1;
    let lane = &mut repr.sequences[0].lanes[1];
    let active = lane.active_take;
    let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
    let mut e = spec.with_id(id);
    e.region = Some(owner);
    take.events.insert(e.key(), e);
    (Document::from_parts(repr).unwrap(), id)
}

/// The MIDI regions on a take of lane 1 (the active one when `take` is
/// `None`): `(id, start, length, name)`, by start.
fn regions_of(d: &Document, take: Option<usize>) -> Vec<(EventId, i64, i64, Option<String>)> {
    let lane = d.lane(SeqId(0), LaneId(1)).unwrap();
    let t = match take {
        Some(i) => lane.takes.iter().nth(i).unwrap(),
        None => lane.active().unwrap(),
    };
    t.events
        .values()
        .filter_map(|e| match &e.body {
            EventBody::MidiRegion { length, name, .. } => {
                Some((e.id, e.tick.0, length.0, name.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The notes on lane 1's active take: `(tick, pitch, owner)`, by tick.
fn owned_notes(d: &Document) -> Vec<(i64, u8, Option<EventId>)> {
    d.lane(SeqId(0), LaneId(1))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some((e.tick.0, pitch, e.region)),
            _ => None,
        })
        .collect()
}

fn tick_note(tick: i64, pitch: u8) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 40_000, Tick(Q / 2)))
}

fn record(d: &Document, l: LaneRecord) -> Document {
    let pass = RecordPass {
        lanes: vec![l],
        ..RecordPass::default()
    };
    apply(d, &Command::Record(pass)).unwrap().doc
}

#[test]
fn a_recorded_pass_gets_one_bar_rounded_region() {
    let mut l = lane_record(1);
    // Heard from a beat into bar 2 to the start of bar 3's second half.
    l.active.window = Some((Tick(BAR + Q + 10), Tick(2 * BAR + 2 * Q)));
    l.active.events = vec![tick_note(BAR + Q + 10, 70), tick_note(2 * BAR + Q, 71)];
    let d = record(&empty_b(), l);
    let regions = regions_of(&d, None);
    assert_eq!(regions.len(), 1, "one region per pass: {regions:?}");
    let (rid, start, length, name) = regions[0].clone();
    assert_eq!((start, length), (BAR, 2 * BAR), "rounded out to bar lines");
    assert_eq!(name.as_deref(), Some("B"), "named after the track");
    assert_eq!(
        owned_notes(&d),
        vec![(BAR + Q + 10, 70, Some(rid)), (2 * BAR + Q, 71, Some(rid))]
    );
}

#[test]
fn a_pass_without_a_window_follows_the_insert_rule() {
    let mut l = lane_record(1);
    l.active.events = vec![tick_note(Q, 70), tick_note(2 * Q, 71)];
    let d = record(&empty_b(), l);
    let regions = regions_of(&d, None);
    assert_eq!(regions.len(), 1);
    assert_eq!((regions[0].1, regions[0].2), (0, BAR));
    assert!(owned_notes(&d).iter().all(|n| n.2 == Some(regions[0].0)));
}

#[test]
fn overdub_joins_the_latest_overlapping_region_and_grows_it() {
    // R1 [0, 2 bars) holds a note; R2 [1 bar, 2 bars) starts later.
    let (d, r1) = put(
        &empty_b(),
        vec![EventSpec::new(
            Tick(0),
            EventBody::midi_region(Tick(2 * BAR)),
        )],
    );
    let r1 = r1[0];
    let (d, old) = put(&d, vec![tick_note(Q, 60)]);
    assert_eq!(d.event(old[0]).unwrap().0.region, Some(r1));
    let (d, r2) = put(
        &d,
        vec![EventSpec::new(Tick(BAR), EventBody::midi_region(Tick(BAR)))],
    );
    let r2 = r2[0];
    let mut l = lane_record(1);
    l.active.window = Some((Tick(BAR + Q), Tick(3 * BAR - Q)));
    l.active.events = vec![tick_note(BAR + Q, 70), tick_note(2 * BAR + Q, 71)];
    let after = record(&d, l);
    let regions = regions_of(&after, None);
    assert_eq!(regions.len(), 2, "no new region: {regions:?}");
    // R1 is untouched; R2 owns the new notes and grows to cover them.
    assert!(regions.contains(&(r1, 0, 2 * BAR, None)));
    let r2_now = regions.iter().find(|r| r.0 == r2).unwrap();
    assert_eq!((r2_now.1, r2_now.2), (BAR, 2 * BAR));
    // Nothing lost or doubled: the old note stays with R1.
    assert_eq!(
        owned_notes(&after),
        vec![
            (Q, 60, Some(r1)),
            (BAR + Q, 70, Some(r2)),
            (2 * BAR + Q, 71, Some(r2)),
        ]
    );
}

#[test]
fn overdub_with_no_region_under_it_makes_a_new_one() {
    let (d, r1) = put(
        &empty_b(),
        vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(BAR)))],
    );
    let mut l = lane_record(1);
    l.active.window = Some((Tick(2 * BAR), Tick(3 * BAR)));
    l.active.events = vec![tick_note(2 * BAR + Q, 70)];
    let after = record(&d, l);
    let regions = regions_of(&after, None);
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].0, r1[0]);
    assert_eq!((regions[1].1, regions[1].2), (2 * BAR, BAR));
    assert_eq!(
        owned_notes(&after),
        vec![(2 * BAR + Q, 70, Some(regions[1].0))]
    );
}

/// A region [0, 2 bars) set to `loop_count`, muted or not, and a pass
/// recorded in its second bar: `(before, region, after)`.
fn overdub_on(loop_count: LoopCount, mute: bool) -> (Document, EventId, Document) {
    let mut body = EventBody::midi_region(Tick(2 * BAR));
    if let EventBody::MidiRegion { loop_count: lc, .. } = &mut body {
        *lc = loop_count;
    }
    let mut spec = EventSpec::new(Tick(0), body);
    spec.mute = mute;
    // Another track's note at bar 8 gives a Fill loop bars to fill.
    let far = Command::Event(EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(0),
        events: vec![tick_note(7 * BAR, 60)],
    });
    let (d, r) = put(&apply(&empty_b(), &far).unwrap().doc, vec![spec]);
    let mut l = lane_record(1);
    l.active.window = Some((Tick(BAR), Tick(2 * BAR)));
    l.active.events = vec![tick_note(BAR + Q, 70)];
    let after = record(&d, l);
    (d, r[0], after)
}

/// Owner, 2026-12-23: a pass over a muted or looped region gets a region
/// of its own, so its notes are heard and only once.
#[test]
fn overdub_on_a_muted_or_looped_region_makes_a_new_one() {
    for (loops, mute, start) in [
        (LoopCount::Count(1), true, BAR),
        (LoopCount::Count(3), false, BAR),
        // It starts with the loop: a later start would be the loop's next
        // region, and stop it there.
        (LoopCount::Fill, false, 0),
    ] {
        let (before, old, after) = overdub_on(loops, mute);
        assert_eq!(
            after.event(old).unwrap().0,
            before.event(old).unwrap().0,
            "{loops:?}: the old region is untouched"
        );
        let regions = regions_of(&after, None);
        assert_eq!(regions.len(), 2, "{loops:?}: {regions:?}");
        let new = regions.iter().find(|r| r.0 != old).unwrap();
        assert_eq!((new.1, new.1 + new.2), (start, 2 * BAR), "{loops:?}");
        assert!(!after.event(new.0).unwrap().0.mute, "{loops:?}");
        assert_eq!(owned_notes(&after), vec![(BAR + Q, 70, Some(new.0))]);
    }
}

/// The next pass over the same bars joins the region the first one made.
#[test]
fn a_second_overdub_on_a_looped_region_joins_the_new_one() {
    for loops in [LoopCount::Count(3), LoopCount::Fill] {
        let (_, old, once) = overdub_on(loops, false);
        let mut l = lane_record(1);
        l.active.window = Some((Tick(BAR), Tick(2 * BAR)));
        l.active.events = vec![tick_note(BAR + 2 * Q, 71)];
        let twice = record(&once, l);
        assert_eq!(regions_of(&twice, None).len(), 2, "{loops:?}");
        let notes = owned_notes(&twice);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].2, notes[1].2, "{loops:?}: one region");
        assert_ne!(notes[0].2, Some(old));
    }
}

/// A loop until the next region goes on as long as it did.
#[test]
fn overdub_leaves_a_fill_loops_repeats_as_they_were() {
    let (before, old, after) = overdub_on(LoopCount::Fill, false);
    assert_eq!(ghost_spans(&after, old), ghost_spans(&before, old));
    assert!(!ghost_spans(&after, old).is_empty(), "it repeats");
}

/// So it does when the pass lies wholly over its repeats, and its notes
/// still get a region of their own.
#[test]
fn overdub_over_a_fill_loops_repeats_leaves_them_playing() {
    let (before, old, _) = overdub_on(LoopCount::Fill, false);
    let mut l = lane_record(1);
    l.active.window = Some((Tick(4 * BAR), Tick(5 * BAR)));
    l.active.events = vec![tick_note(4 * BAR + Q, 70)];
    let after = record(&before, l);
    assert_eq!(ghost_spans(&after, old), ghost_spans(&before, old));
    let new = *regions_of(&after, None)
        .iter()
        .map(|(id, ..)| id)
        .find(|id| **id != old)
        .unwrap();
    assert_eq!(
        owned_notes(&after),
        vec![(4 * BAR + Q, 70, Some(new))],
        "heard, and only once"
    );
}

/// A pass from a loop's repeats into the region that stops it does not
/// pull that region's start back over the repeats.
#[test]
fn overdub_from_a_fill_loops_repeats_into_the_next_region_leaves_both() {
    let (d, old, _) = overdub_on(LoopCount::Fill, false);
    let (before, next) = put(
        &d,
        vec![EventSpec::new(
            Tick(5 * BAR),
            EventBody::midi_region(Tick(BAR)),
        )],
    );
    let mut l = lane_record(1);
    l.active.window = Some((Tick(3 * BAR), Tick(6 * BAR)));
    l.active.events = vec![tick_note(3 * BAR + Q, 70), tick_note(5 * BAR + Q, 71)];
    let after = record(&before, l);
    assert_eq!(ghost_spans(&after, old), ghost_spans(&before, old));
    assert_eq!(
        after.event(next[0]).unwrap().0,
        before.event(next[0]).unwrap().0
    );
    let notes = owned_notes(&after);
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].2, notes[1].2, "one region holds the pass");
}

/// Lane 1 with region R [0, 4 bars) owning notes just before bar 1 (64),
/// at bar 1 (65), at bar 2 (66) and at bar 3 (67), and region W
/// [1 bar + 1 beat, 2 bars) wholly inside bars 1–3 owning a note (68).
/// Returns `(doc, R, W)`.
fn replace_fixture() -> (Document, EventId, EventId) {
    let (d, r) = put(
        &empty_b(),
        vec![EventSpec::new(
            Tick(0),
            EventBody::midi_region(Tick(4 * BAR)),
        )],
    );
    let r = r[0];
    let (d, _) = put(
        &d,
        vec![
            // Ends before bar 1, so the split leaves it whole.
            EventSpec::new(Tick(BAR - 10), EventBody::note(64, 40_000, Tick(5))),
            tick_note(BAR, 65),
            tick_note(2 * BAR, 66),
            tick_note(3 * BAR, 67),
        ],
    );
    let (d, w) = put(
        &d,
        vec![EventSpec::new(
            Tick(BAR + Q),
            EventBody::midi_region(Tick(3 * Q)),
        )],
    );
    let w = w[0];
    let (d, n) = put(&d, vec![tick_note(BAR + 2 * Q, 68)]);
    assert_eq!(
        d.event(n[0]).unwrap().0.region,
        Some(w),
        "latest start owns"
    );
    for (t, _, o) in owned_notes(&d) {
        if t != BAR + 2 * Q {
            assert_eq!(o, Some(r));
        }
    }
    (d, r, w)
}

fn replace_pass() -> LaneRecord {
    let mut l = lane_record(1);
    l.clear = vec![(Tick(BAR), Tick(3 * BAR))];
    l.active.window = Some((Tick(BAR), Tick(3 * BAR)));
    l.active.events = vec![tick_note(BAR + Q, 90)];
    l
}

#[test]
fn replace_splits_and_removes_regions_in_the_cleared_range() {
    let (d, r, w) = replace_fixture();
    let after = record(&d, replace_pass());
    let regions = regions_of(&after, None);
    assert_eq!(regions.len(), 3, "{regions:?}");
    // R keeps the part before the range; W and R's middle piece are gone.
    assert_eq!((regions[0].0, regions[0].1, regions[0].2), (r, 0, BAR));
    assert!(!regions.iter().any(|x| x.0 == w));
    let new = regions.iter().find(|x| x.1 == BAR).unwrap().0;
    assert_eq!((regions[1].1, regions[1].2), (BAR, 2 * BAR));
    let right = regions.iter().find(|x| x.1 == 3 * BAR).unwrap();
    assert_eq!(right.2, BAR);
    assert_eq!(right.3, None, "a piece keeps its region's name");
    // Just outside each edge survives, with its piece; the range's notes
    // went; the new note is in the new region.
    assert_eq!(
        owned_notes(&after),
        vec![
            (BAR - 10, 64, Some(r)),
            (BAR + Q, 90, Some(new)),
            (3 * BAR, 67, Some(right.0)),
        ]
    );
}

#[test]
fn replace_leaves_other_takes_alone() {
    let (d, _, _) = replace_fixture();
    // A second take on lane 1 with a note inside the range, then back to
    // the first.
    let d = apply(
        &d,
        &Command::Lane(LaneCmd::AddTake {
            seq: SeqId(0),
            lane: LaneId(1),
            name: "Two".into(),
        }),
    )
    .unwrap()
    .doc;
    let (d, other) = put(&d, vec![tick_note(2 * BAR, 50)]);
    let first = d.lane(SeqId(0), LaneId(1)).unwrap().takes[0].id;
    let d = apply(
        &d,
        &Command::Lane(LaneCmd::SetActiveTake {
            seq: SeqId(0),
            lane: LaneId(1),
            take: first,
        }),
    )
    .unwrap()
    .doc;
    let before_other = regions_of(&d, Some(1));
    let after = record(&d, replace_pass());
    assert!(after.event(other[0]).is_ok(), "another take's note stays");
    assert_eq!(regions_of(&after, Some(1)), before_other);
}

#[test]
fn replace_keeps_a_region_owning_events_outside_the_range() {
    // H [1 bar + 1 beat, 2 bars) is wholly inside the range but owns a
    // hidden note at bar 3 + 1 beat, past the range's end.
    let (d, h) = put(
        &empty_b(),
        vec![EventSpec::new(
            Tick(BAR + Q),
            EventBody::midi_region(Tick(3 * Q)),
        )],
    );
    let h = h[0];
    let (d, inside) = put(&d, vec![tick_note(BAR + 2 * Q, 61)]);
    let (d, hidden) = place_owned(&d, tick_note(3 * BAR + Q, 62), h);
    let after = record(&d, replace_pass());
    assert!(after.event(inside[0]).is_err(), "the range's note goes");
    assert_eq!(after.event(hidden).unwrap().0.region, Some(h));
    assert!(after.event(h).is_ok(), "its region stays with it");
}

/// A region the range misses keeps the notes its window hides, though they
/// lie in the range: they did not play there.
#[test]
fn replace_keeps_hidden_notes_of_a_region_outside_the_range() {
    // H is bar 1, with hidden notes in bars 2 and 4.
    let (d, h) = put(
        &empty_b(),
        vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(BAR)))],
    );
    let h = h[0];
    let (d, near) = place_owned(&d, tick_note(BAR + Q, 61), h);
    let (d, far) = place_owned(&d, tick_note(3 * BAR, 62), h);
    // A region in bar 2 that the range does cover.
    let (d, over) = put(
        &d,
        vec![EventSpec::new(Tick(BAR), EventBody::midi_region(Tick(BAR)))],
    );
    let (d, played) = place_owned(&d, tick_note(BAR + 2 * Q, 63), over[0]);
    let mut l = lane_record(1);
    l.clear = vec![(Tick(BAR), Tick(2 * BAR))];
    l.active.window = Some((Tick(BAR), Tick(2 * BAR)));
    l.active.events = vec![tick_note(BAR, 90)];
    let after = record(&d, l);
    assert!(
        after.event(played).is_err(),
        "what played in the range goes"
    );
    assert!(after.event(over[0]).is_err(), "and its region");
    for id in [near, far] {
        let e = after.event(id).expect("a hidden note is kept").0;
        assert_eq!(e.region, Some(h));
    }
    assert_eq!(played_b(&after), vec![(BAR, 90)]);
}

#[test]
fn passes_as_takes_give_one_region_per_take() {
    let mut l = lane_record(1);
    let take = |from: i64, notes: Vec<EventSpec>| RecordedContent {
        events: notes,
        regions: Vec::new(),
        window: Some((Tick(from), Tick(from + 2 * BAR - Q))),
    };
    l.takes = vec![
        (
            "Take 2".into(),
            take(Q, vec![tick_note(Q, 70), tick_note(BAR + Q, 71)]),
        ),
        ("Take 3".into(), take(Q, vec![tick_note(2 * Q, 72)])),
    ];
    let d = record(&empty_b(), l);
    for (i, pitches) in [(1usize, vec![70u8, 71]), (2, vec![72])] {
        let regions = regions_of(&d, Some(i));
        assert_eq!(regions.len(), 1, "take {i}: {regions:?}");
        assert_eq!((regions[0].1, regions[0].2), (0, 2 * BAR));
        assert_eq!(regions[0].3.as_deref(), Some("B"));
        let t = d
            .lane(SeqId(0), LaneId(1))
            .unwrap()
            .takes
            .iter()
            .nth(i)
            .unwrap();
        let got: Vec<u8> = t
            .events
            .values()
            .filter_map(|e| match e.body {
                EventBody::Note { pitch, .. } => {
                    assert_eq!(e.region, Some(regions[0].0));
                    Some(pitch)
                }
                _ => None,
            })
            .collect();
        assert_eq!(got, pitches);
    }
}

#[test]
fn record_undoes_in_one_step() {
    let f = ViewFilter::default();
    let (d, _, _) = replace_fixture();
    let mut merge = lane_record(1);
    merge.active.window = Some((Tick(BAR), Tick(5 * BAR)));
    merge.active.events = vec![tick_note(4 * BAR + Q, 80)];
    for l in [replace_pass(), merge] {
        let mut h = History::new(d.clone());
        h.begin_group().unwrap();
        h.execute(
            &Command::Record(RecordPass {
                lanes: vec![l],
                ..RecordPass::default()
            }),
            &f,
        )
        .unwrap();
        h.end_group("Record").unwrap();
        assert_ne!(h.doc(), &d);
        assert_eq!(h.undo_depth(), 1);
        h.undo().unwrap();
        assert_eq!(h.doc(), &d, "the exact regions and events come back");
        assert_eq!(h.undo_depth(), 0);
    }
}

/// What lane 1 plays: `(tick, pitch)`, by tick.
fn played_b(d: &Document) -> Vec<(i64, u8)> {
    let filter = ViewFilter {
        hidden_lanes: [LaneId(0)].into_iter().collect(),
        ..ViewFilter::default()
    };
    let mut out: Vec<(i64, u8)> = core_model::query::flatten(d, SeqId(0), None, &filter)
        .unwrap()
        .filter_map(|r| match r.body {
            EventBody::Note { pitch, .. } => Some((r.tick.0, pitch)),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// MIDI regions Task 18: a Replace range over a looped region's repeats
/// silences the repeats inside the range and keeps every pass outside it
/// playing as it did (the repeats inside are unrolled into a plain region
/// first, then split and cleared as any region is). The region's own
/// notes, a hidden one included, are kept.
#[test]
fn replace_over_a_looped_region_clears_its_repeats_in_the_range_only() {
    use core_model::command::RegionCmd;
    use core_model::event::LoopCount;
    for loop_count in [LoopCount::Count(4), LoopCount::Fill] {
        let (d, r) = put(
            &empty_b(),
            vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(BAR)))],
        );
        let r = r[0];
        let (d, notes) = put(&d, vec![tick_note(0, 60), tick_note(2 * Q, 62)]);
        let (d, hidden) = place_owned(&d, tick_note(5 * BAR, 63), r);
        // The Fill loop stops at the next region, four bars on.
        let (d, _) = put(
            &d,
            vec![EventSpec::new(
                Tick(4 * BAR),
                EventBody::midi_region(Tick(BAR)),
            )],
        );
        let d = apply(
            &d,
            &Command::Region(RegionCmd::SetLoop {
                regions: vec![r],
                loop_count,
            }),
        )
        .unwrap()
        .doc;
        let before = played_b(&d);
        assert_eq!(before.len(), 8, "{loop_count:?}: four passes: {before:?}");
        let (a, b) = (BAR + Q, 2 * BAR + Q);
        let mut l = lane_record(1);
        l.clear = vec![(Tick(a), Tick(b))];
        l.active.window = Some((Tick(a), Tick(b)));
        l.active.events = vec![tick_note(BAR + 2 * Q, 90)];
        let after = record(&d, l);
        let mut want: Vec<(i64, u8)> = before
            .iter()
            .copied()
            .filter(|(t, _)| !(a <= *t && *t < b))
            .collect();
        want.push((BAR + 2 * Q, 90));
        want.sort();
        assert_eq!(played_b(&after), want, "{loop_count:?}");
        // The region's own notes stay with it, the hidden one hidden.
        for id in notes.iter().chain([&hidden]) {
            assert_eq!(after.event(*id).unwrap().0.region, Some(r), "{id:?}");
        }
        assert!(!want.iter().any(|(_, p)| *p == 63));
    }
}

/// What the whole song plays: `(tick, pitch)`, by tick.
fn played_all(d: &Document) -> Vec<(i64, u8)> {
    let mut out: Vec<(i64, u8)> =
        core_model::query::flatten(d, SeqId(0), None, &ViewFilter::default())
            .unwrap()
            .filter_map(|r| match r.body {
                EventBody::Note { pitch, .. } => Some((r.tick.0, pitch)),
                _ => None,
            })
            .collect();
    out.sort();
    out
}

/// Task 18 fix round 1 (review I-1): Replace over an Until next region
/// loop with no next region and no lane length, so it fills to the song's
/// end from the other events: a 3-bar loop in an 8-bar song, its last pass
/// cut at bar 8. What plays outside the range and the song's length stay
/// exactly as they were, for one range and for two.
#[test]
fn replace_over_a_fill_loop_to_the_song_end_keeps_the_rest_and_the_length() {
    use core_model::command::RegionCmd;
    use core_model::event::LoopCount;
    let ranges: [&[(i64, i64)]; 3] = [
        &[(4 * BAR, 5 * BAR)],
        &[(Q, 2 * BAR), (3 * BAR + Q, 4 * BAR)],
        &[(7 * BAR + Q, 8 * BAR)],
    ];
    for clear in ranges {
        let (d, r) = put(
            &empty_b(),
            vec![EventSpec::new(
                Tick(0),
                EventBody::midi_region(Tick(3 * BAR)),
            )],
        );
        let r = r[0];
        let (d, _) = put(&d, vec![tick_note(0, 60), tick_note(2 * BAR, 62)]);
        // Lane 0 ("S"'s first track): a note in bar 8 makes the song 8 bars.
        let d = apply(
            &d,
            &Command::Event(EventCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(0),
                events: vec![tick_note(7 * BAR, 50)],
            }),
        )
        .unwrap()
        .doc;
        let d = apply(
            &d,
            &Command::Region(RegionCmd::SetLoop {
                regions: vec![r],
                loop_count: LoopCount::Fill,
            }),
        )
        .unwrap()
        .doc;
        let len = core_model::query::seq_length(&d, SeqId(0)).unwrap();
        assert_eq!(len, Tick(8 * BAR));
        let before = played_all(&d);
        assert_eq!(
            before,
            [
                (0, 60),
                (2 * BAR, 62),
                (3 * BAR, 60),
                (5 * BAR, 62),
                (6 * BAR, 60),
                (7 * BAR, 50)
            ]
        );
        let mut l = lane_record(1);
        l.clear = clear.iter().map(|(a, b)| (Tick(*a), Tick(*b))).collect();
        l.active.window = clear
            .first()
            .map(|(a, _)| (Tick(*a), Tick(clear.last().unwrap().1)));
        let after = record(&d, l);
        let inside = |t: i64| clear.iter().any(|(a, b)| *a <= t && t < *b);
        let want: Vec<(i64, u8)> = before
            .iter()
            .copied()
            .filter(|(t, _)| !inside(*t))
            .collect();
        assert_eq!(played_all(&after), want, "{clear:?}");
        assert_eq!(
            core_model::query::seq_length(&after, SeqId(0)).unwrap(),
            len,
            "{clear:?}"
        );
    }
}

/// Fix round 2: two "Until next region" loops on two tracks, nothing
/// else: lane 1's one-beat loop (pitch 60) and lane 0's six-beat loop
/// (pitch 70), whose first pass ends mid-bar.
fn two_fill_loops() -> (Document, EventId, EventId) {
    use core_model::command::RegionCmd;
    use core_model::event::LoopCount;
    let (d, a) = put(
        &empty_b(),
        vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(Q)))],
    );
    let a = a[0];
    let (d, _) = put(&d, vec![tick_note(0, 60)]);
    let insert0 = |d: &Document, events: Vec<EventSpec>| {
        let x = apply(
            d,
            &Command::Event(EventCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(0),
                events,
            }),
        )
        .unwrap();
        let ids: Vec<EventId> = x
            .report
            .created
            .iter()
            .filter_map(|id| match id {
                AnyId::Event(e) => Some(*e),
                _ => None,
            })
            .collect();
        (x.doc, ids)
    };
    let (d, b) = insert0(
        &d,
        vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(6 * Q)))],
    );
    let b = b[0];
    let (d, _) = insert0(&d, vec![tick_note(0, 70)]);
    let d = apply(
        &d,
        &Command::Region(RegionCmd::SetLoop {
            regions: vec![a, b],
            loop_count: LoopCount::Fill,
        }),
    )
    .unwrap()
    .doc;
    (d, a, b)
}

fn ghost_spans(d: &Document, region: EventId) -> Vec<(i64, i64)> {
    core_model::query::loop_ghosts(d, region)
        .unwrap()
        .into_iter()
        .map(|(a, b)| (a.0, b.0))
        .collect()
}

/// Fix round 2 (re-review): a Replace on one "Until next region" loop
/// never changes what another track's loop plays or draws: the pieces
/// the Replace makes count toward the other loop's end only as far as
/// the loop they came from did (its first pass).
#[test]
fn replace_on_one_fill_loop_leaves_another_tracks_loop_alone() {
    let (d, _, b) = two_fill_loops();
    let before = played_all(&d);
    assert_eq!(
        before,
        (0..8)
            .map(|k| (k * Q, 60))
            .chain([(0, 70)])
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>(),
        "lane 1 fills 8 beats; lane 0 plays once"
    );
    assert!(ghost_spans(&d, b).is_empty());
    let len = core_model::query::seq_length(&d, SeqId(0)).unwrap();
    let mut l = lane_record(1);
    l.clear = vec![(Tick(2 * Q), Tick(3 * Q))];
    l.active.window = Some((Tick(2 * Q), Tick(3 * Q)));
    let after = record(&d, l);
    let want: Vec<(i64, u8)> = before
        .iter()
        .copied()
        .filter(|(t, _)| !(2 * Q <= *t && *t < 3 * Q))
        .collect();
    assert_eq!(played_all(&after), want);
    assert!(ghost_spans(&after, b).is_empty(), "lane 0 still plays once");
    assert_eq!(
        core_model::query::seq_length(&after, SeqId(0)).unwrap(),
        len
    );
    // The pieces keep how far they count through a save and reopen.
    let back = core_model::file::from_json(&core_model::file::to_json(&after).unwrap()).unwrap();
    assert_eq!(back, after);
    assert_eq!(played_all(&back), want);
    assert!(ghost_spans(&back, b).is_empty());
}

/// Fix round 2: the same with both tracks in one Replace pass, lane 1
/// first: lane 0's loop is judged as it was before the pass, so it is
/// split and cleared as the single pass it plays.
#[test]
fn a_multi_lane_replace_leaves_each_loops_end_as_it_was() {
    let (d, _, b) = two_fill_loops();
    let before = played_all(&d);
    let len = core_model::query::seq_length(&d, SeqId(0)).unwrap();
    let range = (Tick(2 * Q), Tick(3 * Q));
    let lanes = [1, 0].map(|lane| {
        let mut l = lane_record(lane);
        l.clear = vec![range];
        l.active.window = Some(range);
        l
    });
    let pass = RecordPass {
        lanes: lanes.to_vec(),
        ..RecordPass::default()
    };
    let after = apply(&d, &Command::Record(pass)).unwrap().doc;
    let want: Vec<(i64, u8)> = before
        .iter()
        .copied()
        .filter(|(t, _)| !(2 * Q <= *t && *t < 3 * Q))
        .collect();
    assert_eq!(played_all(&after), want);
    assert!(ghost_spans(&after, b).is_empty());
    assert_eq!(
        core_model::query::seq_length(&after, SeqId(0)).unwrap(),
        len
    );
}

/// Fix round 3: the round-2 song after its Replace on lane 1 over beats
/// [2, 3), and the piece the Replace left at beat 3 (the passes after the
/// range, playing to beat 8).
fn replaced_two_fill_loops() -> (Document, EventId, EventId) {
    let (d, _, b) = two_fill_loops();
    let mut l = lane_record(1);
    l.clear = vec![(Tick(2 * Q), Tick(3 * Q))];
    l.active.window = Some((Tick(2 * Q), Tick(3 * Q)));
    let d = record(&d, l);
    let piece = d
        .lane(SeqId(0), LaneId(1))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .find(|e| e.tick == Tick(3 * Q) && matches!(e.body, EventBody::MidiRegion { .. }))
        .expect("a piece at beat 3")
        .id;
    (d, piece, b)
}

/// Fix round 3: moving a piece a Replace made counts it in full at its
/// new place, so lane 0's loop fills to the new song end (R15).
#[test]
fn a_moved_replace_piece_counts_in_full_for_another_loop() {
    let (d, piece, b) = replaced_two_fill_loops();
    let d = apply(
        &d,
        &Command::Event(EventCmd::Move {
            events: vec![piece],
            delta: Tick(2 * BAR),
            to_lane: None,
        }),
    )
    .unwrap()
    .doc;
    assert_eq!(
        core_model::query::seq_length(&d, SeqId(0)).unwrap(),
        Tick(4 * BAR)
    );
    assert_eq!(ghost_spans(&d, b), [(6 * Q, 12 * Q), (12 * Q, 16 * Q)]);
}

/// Fix round 3: a copy of a piece a Replace made counts in full.
#[test]
fn a_duplicated_replace_piece_counts_in_full_for_another_loop() {
    let (d, piece, b) = replaced_two_fill_loops();
    let d = apply(
        &d,
        &Command::Event(EventCmd::Duplicate {
            events: vec![piece],
            ticks: Tick(2 * BAR),
            semitones: 0,
        }),
    )
    .unwrap()
    .doc;
    assert_eq!(
        core_model::query::seq_length(&d, SeqId(0)).unwrap(),
        Tick(4 * BAR)
    );
    assert_eq!(ghost_spans(&d, b), [(6 * Q, 12 * Q), (12 * Q, 16 * Q)]);
}

/// Fix round 3: trimming a piece a Replace made (here its start a beat
/// earlier, two beats a pass) counts it in full: it plays to beat 12.
#[test]
fn a_trimmed_replace_piece_counts_in_full_for_another_loop() {
    use core_model::command::RegionCmd;
    let (d, piece, b) = replaced_two_fill_loops();
    let d = apply(
        &d,
        &Command::Region(RegionCmd::Trim {
            region: piece,
            start: Tick(2 * Q),
            length: Tick(2 * Q),
        }),
    )
    .unwrap()
    .doc;
    assert_eq!(ghost_spans(&d, b), [(6 * Q, 12 * Q)]);
}

// --- An overdub that joins a region changes nothing else (review of
// recording into patterns, older faults B and D). ---

/// A one-bar region at bar `at` (from 0) owning a note on its first beat.
fn bar_region(d: &Document, at: i64, pitch: u8, loops: LoopCount) -> (Document, EventId) {
    let mut body = EventBody::midi_region(Tick(BAR));
    if let EventBody::MidiRegion { loop_count, .. } = &mut body {
        *loop_count = loops;
    }
    let (d, r) = put(d, vec![EventSpec::new(Tick(at * BAR), body)]);
    let (d, _) = place_owned(&d, tick_note(at * BAR, pitch), r[0]);
    (d, r[0])
}

/// `d` with `l` recorded as one step, which Undo takes back and Redo
/// brings again, both exactly.
fn record_step(d: &Document, l: LaneRecord) -> Document {
    let mut h = History::new(d.clone());
    let pass = RecordPass {
        lanes: vec![l],
        ..RecordPass::default()
    };
    h.execute(&Command::Record(pass), &ViewFilter::default())
        .unwrap();
    let after = h.doc().clone();
    assert!(core_model::rules::validate(&after).is_empty());
    h.undo().unwrap();
    assert_eq!(h.doc(), d, "undo");
    h.redo().unwrap();
    assert_eq!(h.doc(), &after, "redo");
    after
}

/// Overdubs `notes` on lane 1, heard over `[a, b)`.
fn overdub(d: &Document, (a, b): (i64, i64), notes: &[(i64, u8)]) -> Document {
    let mut l = lane_record(1);
    l.active.window = Some((Tick(a), Tick(b)));
    l.active.events = notes.iter().map(|(t, p)| tick_note(*t, *p)).collect();
    record_step(d, l)
}

/// Region `region` trimmed to `[a, b)`.
fn trimmed(d: &Document, region: EventId, (a, b): (i64, i64)) -> Document {
    let trim = core_model::command::RegionCmd::Trim {
        region,
        start: Tick(a),
        length: Tick(b - a),
    };
    apply(d, &Command::Region(trim)).unwrap().doc
}

/// A part over bars 1 to 6, a note (40) on every beat, trimmed to `[a, b)`.
fn trimmed_part((a, b): (i64, i64)) -> (Document, EventId) {
    let notes: Vec<_> = (0..24).map(|q| (q * Q, 40)).collect();
    let d = overdub(&empty_b(), (0, 6 * BAR), &notes);
    let region = owner_of(&d, 40);
    (trimmed(&d, region, (a, b)), region)
}

/// Overdubs `beats` over `[a, b)` three times, a pitch (90, 91, 92) for
/// each pass; checks that only the passes are new, and returns how many
/// regions there are after each.
fn three_passes(before: &Document, (a, b): (i64, i64), beats: &[i64]) -> (Vec<usize>, Document) {
    let mut d = before.clone();
    let mut count = Vec::new();
    for pitch in 90..93 {
        let notes: Vec<_> = beats.iter().map(|q| (q * Q, pitch)).collect();
        let after = overdub(&d, (a, b), &notes);
        let mut want = heard_b(&d);
        want.extend(notes.iter().map(|(t, p)| (*t, u32::from(*p), t + Q / 2)));
        want.sort();
        assert_eq!(heard_b(&after), want, "pass {pitch}");
        count.push(regions_of(&after, None).len());
        d = after;
    }
    (count, d)
}

/// The owner of the note with `pitch` on lane 1.
fn owner_of(d: &Document, pitch: u8) -> EventId {
    let n = owned_notes(d);
    n.iter().find(|n| n.1 == pitch).unwrap().2.unwrap()
}

/// `after` plays `before` and `notes`, and holds each of `before`'s events
/// as it was.
fn assert_only_added(before: &Document, after: &Document, notes: &[(i64, u8)]) {
    let mut want = played_b(before);
    want.extend(notes);
    want.sort();
    assert_eq!(played_b(after), want);
    let (b, a) = (
        before.lane(SeqId(0), LaneId(1)).unwrap().active().unwrap(),
        after.lane(SeqId(0), LaneId(1)).unwrap().active().unwrap(),
    );
    for (k, e) in &b.events {
        assert_eq!(a.events.get(k), Some(e), "an old event changed");
    }
}

/// B: bar 1 loops until the region in bar 3; an overdub from bar 1 across
/// bar 3 must not pull that region back to bar 1, or the loop runs on.
#[test]
fn overdub_from_a_fill_loops_first_bar_into_the_next_region_leaves_both() {
    let far = Command::Event(EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(0),
        events: vec![tick_note(7 * BAR, 60)],
    });
    let d = apply(&empty_b(), &far).unwrap().doc;
    let (d, old) = bar_region(&d, 0, 40, LoopCount::Fill);
    let (before, next) = bar_region(&d, 2, 41, LoopCount::Count(1));
    let notes = [(Q, 90), (2 * BAR + Q, 91)];
    let after = overdub(&before, (0, 3 * BAR), &notes);
    assert_only_added(&before, &after, &notes);
    assert_eq!(ghost_spans(&after, old), ghost_spans(&before, old));
    assert_eq!(owner_of(&after, 90), owner_of(&after, 91), "one region");
    assert!(![old, next].contains(&owner_of(&after, 90)));
}

/// With another region between them the loop stops there either way, so
/// the overdub joins the latest region as it always did.
#[test]
fn overdub_still_joins_a_region_that_does_not_stop_the_fill_loop() {
    let (d, old) = bar_region(&empty_b(), 0, 40, LoopCount::Fill);
    let (d, _) = bar_region(&d, 2, 41, LoopCount::Count(1));
    let (before, last) = bar_region(&d, 4, 42, LoopCount::Count(1));
    let after = overdub(&before, (0, 5 * BAR), &[(Q, 90), (4 * BAR + Q, 91)]);
    assert_eq!(owner_of(&after, 90), last);
    assert_eq!(ghost_spans(&after, old), ghost_spans(&before, old));
    let mut want = played_b(&before);
    want.extend([(Q, 90), (4 * BAR + Q, 91)]);
    want.sort();
    assert_eq!(played_b(&after), want);
}

/// Nor does the overdub leave a region that starts inside the loop's
/// first pass: the loop plays that pass once either way.
#[test]
fn overdub_still_joins_a_region_inside_the_fill_loops_first_pass() {
    let mut body = EventBody::midi_region(Tick(2 * BAR));
    if let EventBody::MidiRegion { loop_count, .. } = &mut body {
        *loop_count = LoopCount::Fill;
    }
    let (d, old) = put(&empty_b(), vec![EventSpec::new(Tick(0), body)]);
    let (d, next) = bar_region(&d, 1, 41, LoopCount::Count(1));
    let (before, _) = bar_region(&d, 2, 42, LoopCount::Count(1));
    let after = overdub(&before, (0, 2 * BAR), &[(Q, 90), (BAR + Q, 91)]);
    assert_eq!(owner_of(&after, 90), next);
    assert_eq!(regions_of(&after, None).len(), 3);
    assert_eq!(ghost_spans(&after, old[0]), ghost_spans(&before, old[0]));
}

/// D: a region over bars 3 and 4 with an event hidden in bar 2 or bar 5.
/// An overdub that would grow it over the hidden event gets its own region.
#[test]
fn overdub_never_uncovers_what_a_trim_hid() {
    let cc = |t: i64| EventSpec::new(Tick(t), EventBody::Cc { index: 1, value: 5 });
    let after_end = [(3 * BAR, 90), (4 * BAR + 2 * Q, 91)];
    let before_start = [(BAR + 2 * Q, 90), (2 * BAR + Q, 91)];
    for (hidden, notes) in [
        (tick_note(4 * BAR + Q, 50), after_end),
        (cc(4 * BAR + Q), after_end),
        (tick_note(BAR + Q, 50), before_start),
        (cc(BAR + Q), before_start),
    ] {
        let (d, r) = put(
            &empty_b(),
            vec![EventSpec::new(
                Tick(2 * BAR),
                EventBody::midi_region(Tick(2 * BAR)),
            )],
        );
        let (d, _) = place_owned(&d, tick_note(2 * BAR, 40), r[0]);
        let (before, _) = place_owned(&d, hidden.clone(), r[0]);
        let window = (notes[0].0, notes[1].0 + Q);
        let after = overdub(&before, window, &notes);
        assert_only_added(&before, &after, &notes);
        assert_eq!(regions_of(&after, None).len(), 2, "{hidden:?}");
        assert_eq!(owner_of(&after, 90), owner_of(&after, 91));
        assert_ne!(owner_of(&after, 90), r[0]);
    }
}

/// A region whose hidden events stay hidden still takes the overdub:
/// recorded inside it, or grown on the other side or not that far.
#[test]
fn overdub_joins_a_trimmed_region_when_the_hidden_events_stay_hidden() {
    let (d, r) = put(
        &empty_b(),
        vec![EventSpec::new(
            Tick(2 * BAR),
            EventBody::midi_region(Tick(2 * BAR)),
        )],
    );
    let (d, _) = place_owned(&d, tick_note(2 * BAR, 40), r[0]);
    let (d, _) = place_owned(&d, tick_note(Q, 50), r[0]);
    let (before, _) = place_owned(&d, tick_note(5 * BAR, 51), r[0]);
    for notes in [
        [(2 * BAR + Q, 90), (3 * BAR + Q, 91)],
        [(2 * BAR + Q, 90), (4 * BAR + Q, 91)],
        [(BAR + Q, 90), (3 * BAR + Q, 91)],
    ] {
        let after = overdub(&before, (notes[0].0, notes[1].0 + Q), &notes);
        assert_eq!(owner_of(&after, 90), r[0]);
        assert_eq!(regions_of(&after, None).len(), 1);
        let mut want = played_b(&before);
        want.extend(notes);
        want.sort();
        assert_eq!(played_b(&after), want);
    }
}

/// D, for a held note: the end of a note that a trim cut off stays cut.
#[test]
fn overdub_never_lengthens_a_held_note_a_trim_cut() {
    let mut l = lane_record(1);
    l.active.window = Some((Tick(0), Tick(4 * BAR)));
    let pad = EventBody::note(40, 40_000, Tick(4 * BAR));
    l.active.events = vec![EventSpec::new(Tick(0), pad)];
    let d = record(&empty_b(), l);
    let region = owner_of(&d, 40);
    let before = trimmed(&d, region, (0, 2 * BAR));
    assert_eq!(heard_b(&before), vec![(0, 40, 2 * BAR)]);
    // Bars 2 and 3: past the end, so not into the pad's region.
    let (count, after) = three_passes(&before, (BAR, 3 * BAR), &[4, 9]);
    assert_eq!(count, vec![2, 2, 2]);
    assert_ne!(owner_of(&after, 90), region);
    // Bar 2 alone: inside it, so into it.
    let (count, after) = three_passes(&before, (BAR, 2 * BAR), &[4]);
    assert_eq!(count, vec![1, 1, 1]);
    assert_eq!(owner_of(&after, 90), region);
}

/// Passes that a trimmed region can't take share the region the first one
/// made, on either side of it.
#[test]
fn further_overdubs_over_a_trimmed_region_join_the_first_ones_region() {
    let (before, region) = trimmed_part((BAR, 3 * BAR));
    for (span, beats) in [
        ((2 * BAR, 5 * BAR), [9, 18]),
        ((0, 3 * BAR), [1, 9]),
        ((0, 5 * BAR), [1, 18]),
    ] {
        let (count, after) = three_passes(&before, span, &beats);
        assert_eq!(count, vec![2, 2, 2], "{span:?}");
        let new = owner_of(&after, 90);
        assert_ne!(new, region);
        assert_eq!((owner_of(&after, 91), owner_of(&after, 92)), (new, new));
        assert_eq!(after.event(region).unwrap(), before.event(region).unwrap());
    }
}

/// So do passes from a loop, its first bar or its repeats, into the region
/// that stops it.
#[test]
fn further_overdubs_from_a_loop_into_the_next_region_join_the_first_ones_region() {
    let (d, old) = bar_region(&empty_b(), 0, 40, LoopCount::Fill);
    let (before, next) = bar_region(&d, 4, 41, LoopCount::Count(1));
    for (span, beats) in [((0, 5 * BAR), [1, 17]), ((2 * BAR, 5 * BAR), [9, 17])] {
        let (count, after) = three_passes(&before, span, &beats);
        assert_eq!(count, vec![3, 3, 3], "{span:?}");
        let new = owner_of(&after, 90);
        assert!(![old, next].contains(&new));
        assert_eq!((owner_of(&after, 91), owner_of(&after, 92)), (new, new));
        assert_eq!(ghost_spans(&after, old), ghost_spans(&before, old));
    }
}

/// A pass wholly inside a region trimmed in the middle of a bar joins it,
/// and the region keeps the edges the user gave it.
#[test]
fn overdub_inside_a_region_trimmed_mid_bar_joins_it_as_it_is() {
    for (window, beats) in [
        ((BAR, 2 * BAR + 2 * Q), [4, 9]),
        ((BAR + Q, 3 * BAR), [5, 11]),
        ((BAR + Q, 2 * BAR + 2 * Q), [5, 9]),
    ] {
        let (before, region) = trimmed_part(window);
        let (count, after) = three_passes(&before, window, &beats);
        assert_eq!(count, vec![1, 1, 1], "{window:?}");
        assert_eq!(owner_of(&after, 90), region);
        assert_eq!(after.event(region).unwrap(), before.event(region).unwrap());
    }
    // A note that rings past the end does not fit.
    let (before, region) = trimmed_part((BAR, 2 * BAR + 2 * Q));
    let mut l = lane_record(1);
    l.active.window = Some((Tick(BAR), Tick(3 * BAR)));
    let long = EventBody::note(90, 40_000, Tick(2 * Q));
    l.active.events = vec![EventSpec::new(Tick(2 * BAR + Q), long)];
    let after = record_step(&before, l);
    assert_ne!(owner_of(&after, 90), region);
    let end = 2 * BAR + 3 * Q;
    assert!(heard_b(&after).contains(&(2 * BAR + Q, 90, end)));
}

/// Rolling from the top and coming in with a pickup before the part: the
/// part takes the notes, with or without a long region under it.
#[test]
fn overdub_with_a_pickup_joins_the_part_not_an_older_region_below() {
    for backing in [false, true] {
        let mut d = empty_b();
        if backing {
            let body = EventBody::midi_region(Tick(16 * BAR));
            d = put(&d, vec![EventSpec::new(Tick(0), body)]).0;
        }
        let body = EventBody::midi_region(Tick(4 * BAR));
        let (before, part) = put(&d, vec![EventSpec::new(Tick(4 * BAR), body)]);
        // Record from bar 1; the first note is on the last beat of bar 4.
        let (count, after) = three_passes(&before, (0, 8 * BAR), &[15, 17, 31]);
        let n = 1 + usize::from(backing);
        assert_eq!(count, vec![n; 3], "backing {backing}");
        for pitch in 90..93 {
            assert_eq!(owner_of(&after, pitch), part[0], "backing {backing}");
        }
        // The part grows by the pickup's bar.
        let grown = (part[0], 3 * BAR, 5 * BAR, None);
        assert!(regions_of(&after, None).contains(&grown));
    }
}

/// What a trimmed part can't take gets a new region, not the older long
/// one below, where nobody would look for it.
#[test]
fn overdub_a_trimmed_part_refuses_does_not_go_into_an_older_region_below() {
    let body = EventBody::midi_region(Tick(16 * BAR));
    let (d, below) = put(&empty_b(), vec![EventSpec::new(Tick(0), body)]);
    let body = EventBody::midi_region(Tick(4 * BAR));
    let (d, part) = put(&d, vec![EventSpec::new(Tick(4 * BAR), body)]);
    let (d, _) = place_owned(&d, tick_note(7 * BAR, 40), part[0]);
    let before = trimmed(&d, part[0], (4 * BAR, 6 * BAR));
    let (count, after) = three_passes(&before, (4 * BAR, 8 * BAR), &[17, 30]);
    assert_eq!(count, vec![3, 3, 3]);
    let new = owner_of(&after, 90);
    assert!(![below[0], part[0]].contains(&new));
    assert_eq!((owner_of(&after, 91), owner_of(&after, 92)), (new, new));
}

/// One region for the property test below, in beats from the song's start:
/// start, length, loop (0: until the next region), muted, and its events
/// as offsets from its start (some before it or past its end, so hidden),
/// each a controller or a note of a length.
type RandomRegion = (i64, i64, u32, bool, Vec<(i64, bool, i64)>);

fn random_region() -> impl Strategy<Value = RandomRegion> {
    (
        prop_oneof![(0i64..6).prop_map(|b| 4 * b), 0i64..24],
        prop_oneof![Just(4i64), Just(8), 1i64..10],
        prop_oneof![3 => Just(1u32), 2 => Just(0), 1 => 2u32..4],
        proptest::bool::weighted(0.15),
        proptest::collection::vec((-6i64..14, any::<bool>(), 1i64..5), 0..5),
    )
}

/// What lane 1 plays, notes and controllers: `(tick, number, end)`, where
/// a controller has a number from 1000 and no end.
fn heard_b(d: &Document) -> Vec<(i64, u32, i64)> {
    let filter = ViewFilter {
        hidden_lanes: [LaneId(0)].into_iter().collect(),
        ..ViewFilter::default()
    };
    let mut out: Vec<_> = core_model::query::flatten(d, SeqId(0), None, &filter)
        .unwrap()
        .filter_map(|r| match r.body {
            EventBody::Note {
                pitch, duration, ..
            } => Some((r.tick.0, u32::from(pitch), (r.tick + duration).0)),
            EventBody::Cc { index, .. } => Some((r.tick.0, 1000 + u32::from(index), 0)),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    /// Whatever regions passes are overdubbed over, everything but the
    /// newest pass plays as before, and that pass is heard whole and once.
    /// However many passes, they add one region at most.
    #[test]
    fn overdub_changes_nothing_but_what_it_adds(
        regions in proptest::collection::vec(random_region(), 1..5),
        from in 0i64..28,
        beats in 1i64..14,
        played in proptest::collection::vec((0i64..14, 1i64..6), 1..4),
        passes in 1u8..4,
    ) {
        // Another track's note far on: the song's end does not move.
        let far = Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![tick_note(40 * BAR, 60)],
        });
        let mut before = apply(&empty_b(), &far).unwrap().doc;
        for (i, (start, len, loops, mute, events)) in regions.iter().enumerate() {
            let mut body = EventBody::midi_region(Tick(len * Q));
            if let EventBody::MidiRegion { loop_count, .. } = &mut body {
                *loop_count = match loops {
                    0 => LoopCount::Fill,
                    n => LoopCount::Count(*n),
                };
            }
            let mut spec = EventSpec::new(Tick(start * Q), body);
            spec.mute = *mute;
            let (d, r) = put(&before, vec![spec]);
            before = d;
            for (at, cc, dur) in events {
                let tick = Tick((start + at).max(0) * Q);
                let n = 10 * (i as u8 + 1);
                let body = if *cc {
                    EventBody::Cc { index: n, value: 5 }
                } else {
                    EventBody::note(n, 40_000, Tick(dur * Q))
                };
                before = place_owned(&before, EventSpec::new(tick, body), r[0]).0;
            }
        }
        let most = regions.len() + 1;
        for pass in 0..passes {
            let mut l = lane_record(1);
            l.active.window = Some((Tick(from * Q), Tick((from + beats) * Q)));
            let mut want = heard_b(&before);
            for (i, (at, dur)) in played.iter().enumerate() {
                let (t, p) = ((from + at % beats) * Q, 100 + 4 * pass + i as u8);
                l.active.events.push(EventSpec::new(
                    Tick(t),
                    EventBody::note(p, 40_000, Tick(dur * Q)),
                ));
                want.push((t, u32::from(p), t + dur * Q));
            }
            want.sort();
            let after = record_step(&before, l);
            prop_assert_eq!(heard_b(&after), want, "pass {}", pass);
            let n = regions_of(&after, None).len();
            prop_assert!(n <= most, "pass {} added another region", pass);
            before = after;
        }
    }

    /// Over plain regions, with nothing trimmed or looped, the pass goes
    /// into the one that starts latest, wherever Record and the notes start.
    #[test]
    fn overdub_over_plain_regions_joins_the_latest(
        regions in proptest::collection::vec(
            (0i64..40, 1i64..20, proptest::collection::vec((0i64..20, 1i64..8), 0..4)),
            1..6,
        ),
        from in 0i64..40,
        beats in 1i64..14,
        played in proptest::collection::vec((0i64..14, 1i64..6), 1..4),
    ) {
        let mut before = empty_b();
        for (start, len, notes) in &regions {
            let body = EventBody::midi_region(Tick(len * Q));
            let (d, r) = put(&before, vec![EventSpec::new(Tick(start * Q), body)]);
            before = d;
            for (at, dur) in notes {
                let at = at % len;
                let body = EventBody::note(40, 40_000, Tick((*dur).min(len - at) * Q));
                let spec = EventSpec::new(Tick((start + at) * Q), body);
                before = place_owned(&before, spec, r[0]).0;
            }
        }
        let mut l = lane_record(1);
        l.active.window = Some((Tick(from * Q), Tick((from + beats) * Q)));
        let mut want = heard_b(&before);
        let mut end = from + beats;
        for (at, dur) in &played {
            let t = from + at % beats;
            end = end.max(t + dur);
            let body = EventBody::note(90, 40_000, Tick(dur * Q));
            l.active.events.push(EventSpec::new(Tick(t * Q), body));
            want.push((t * Q, 90, (t + dur) * Q));
        }
        want.sort();
        // The bars from where Record started to the last note's end.
        let (a, b) = (from / 4 * BAR, (end + 3) / 4 * BAR);
        let latest = regions_of(&before, None)
            .into_iter()
            .filter(|(_, s, len, _)| *s < b && a < s + len)
            .map(|(id, s, ..)| (s, id))
            .max();
        let after = record_step(&before, l);
        prop_assert_eq!(heard_b(&after), want);
        let n = regions_of(&after, None).len();
        match latest {
            Some((_, id)) => {
                prop_assert_eq!(owner_of(&after, 90), id);
                prop_assert_eq!(n, regions.len());
            }
            None => prop_assert_eq!(n, regions.len() + 1),
        }
    }
}

/// An overdub grows no region whose end cuts a note as it plays, though
/// the note ends inside as it is written (play quantize).
#[test]
fn an_overdub_leaves_a_note_cut_as_it_plays() {
    use core_model::lane::QuantizeSpec;
    let (d, r) = bar_region(&empty_b(), 0, 40, LoopCount::Count(1));
    // Plays on beat 4, for a beat; written to end past that.
    let long = EventSpec::new(
        Tick(3 * Q - 300),
        EventBody::note(41, 0x8000, Tick(Q + 300)),
    );
    let (d, _) = place_owned(&d, long, r);
    let mut d = apply(
        &d,
        &Command::Lane(LaneCmd::SetPlayQuantize {
            seq: SeqId(0),
            lane: LaneId(1),
            quantize: Some(QuantizeSpec::grid(Tick(Q), 100)),
        }),
    )
    .unwrap()
    .doc;
    let before = heard_b(&d);
    assert!(before.contains(&(3 * Q, 41, 4 * Q)), "{before:?}");
    d = overdub(&d, (0, 2 * BAR), &[(5 * Q, 90)]);
    let after: Vec<_> = heard_b(&d).into_iter().filter(|n| n.1 != 90).collect();
    assert_eq!(after, before);
}
