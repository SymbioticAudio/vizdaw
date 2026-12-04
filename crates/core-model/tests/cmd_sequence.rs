use core_model::ModelError;
use core_model::command::{Command, SequenceCmd, apply};
use core_model::document::{Document, DocumentRepr, Settings};
use core_model::event::{EventBody, EventSpec};
use core_model::history::History;
use core_model::ids::{AnyId, Counters, EventId, LaneId, SeqId, TakeId};
use core_model::lane::Lane;
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::rules::{MAX_TICKS, validate};
use core_model::selection::ViewFilter;
use core_model::sequence::{KeySlot, LoopRange, SeqLength, Sequence};
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};
use im::Vector;

fn run(d: &Document, c: SequenceCmd) -> core_model::Result<Document> {
    apply(d, &Command::Sequence(c)).map(|a| a.doc)
}

/// Seq 0 ("Song") references seq 1 ("Verse") twice; seq 1 holds one note.
fn song() -> Document {
    let mut song_lane = Lane::new(LaneId(0), TakeId(0), "L");
    for (i, t) in [0, PPQ * 4].into_iter().enumerate() {
        let ev = EventSpec::new(Tick(t), EventBody::reference(SeqId(1))).with_id(EventId(i as u64));
        song_lane
            .takes
            .get_mut(0)
            .unwrap()
            .events
            .insert(ev.key(), ev);
    }
    let mut verse_lane = Lane::new(LaneId(1), TakeId(1), "L");
    let n = EventSpec::new(Tick(0), EventBody::note(60, 100, Tick(PPQ))).with_id(EventId(2));
    verse_lane
        .takes
        .get_mut(0)
        .unwrap()
        .events
        .insert(n.key(), n);
    Document::from_parts(DocumentRepr {
        settings: Settings::default(),
        instruments: vec![],
        outputs: vec![],
        media: vec![],
        sequences: vec![
            Sequence::new(SeqId(0), "Song", Vector::unit(song_lane)),
            Sequence::new(SeqId(1), "Verse", Vector::unit(verse_lane)),
        ],
        mixer: None,
        counters: Counters {
            seq: 2,
            lane: 2,
            take: 2,
            event: 3,
            ..Counters::default()
        },
    })
    .unwrap()
}

#[test]
fn new_sequence_has_one_lane_with_one_take() {
    let a = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "A".into() }),
    )
    .unwrap();
    assert_eq!(
        a.report.created,
        vec![
            AnyId::Seq(SeqId(0)),
            AnyId::Lane(LaneId(0)),
            AnyId::Take(TakeId(0))
        ]
    );
    let s = a.doc.sequence(SeqId(0)).unwrap();
    assert_eq!(s.lanes.len(), 1);
    assert_eq!(s.lanes[0].takes.len(), 1);
    assert!(validate(&a.doc).is_empty());
}

#[test]
fn apply_is_pure() {
    let d = song();
    let before = d.clone();
    let _ = run(
        &d,
        SequenceCmd::Rename {
            seq: SeqId(0),
            name: "X".into(),
        },
    )
    .unwrap();
    assert_eq!(d, before);
}

#[test]
fn duplicate_gets_fresh_ids_and_no_slot() {
    let d = run(
        &song(),
        SequenceCmd::SetKeyboardSlot {
            seq: SeqId(1),
            slot: Some(KeySlot {
                key: "v".into(),
                modifiers: 0,
            }),
        },
    )
    .unwrap();
    let d = run(&d, SequenceCmd::Duplicate { seq: SeqId(1) }).unwrap();
    let copy = d.sequence(SeqId(2)).unwrap();
    assert_eq!(copy.name, "Verse copy");
    assert_eq!(copy.keyboard_slot, None);
    assert_ne!(copy.lanes[0].id, LaneId(1));
    let ev = copy.lanes[0]
        .active()
        .unwrap()
        .events
        .values()
        .next()
        .unwrap();
    assert_eq!(ev.id, EventId(3));
    assert!(d.event(EventId(3)).is_ok());
    assert!(validate(&d).is_empty(), "{:?}", validate(&d));
}

#[test]
fn deleting_a_used_sequence_needs_confirmation() {
    let d = song();
    let err = run(
        &d,
        SequenceCmd::Delete {
            seq: SeqId(1),
            delete_references: false,
        },
    )
    .unwrap_err();
    assert_eq!(
        err,
        ModelError::InUse {
            users: vec![AnyId::Event(EventId(0)), AnyId::Event(EventId(1))]
        }
    );
    let a = apply(
        &d,
        &Command::Sequence(SequenceCmd::Delete {
            seq: SeqId(1),
            delete_references: true,
        }),
    )
    .unwrap();
    assert_eq!(
        a.report.removed,
        vec![
            AnyId::Event(EventId(0)),
            AnyId::Event(EventId(1)),
            AnyId::Seq(SeqId(1))
        ]
    );
    assert!(a.doc.sequence(SeqId(1)).is_err());
    assert!(a.doc.event(EventId(2)).is_err());
    assert!(validate(&a.doc).is_empty());
}

#[test]
fn unused_sequence_deletes_without_confirmation() {
    let d = run(
        &song(),
        SequenceCmd::Delete {
            seq: SeqId(0),
            delete_references: false,
        },
    )
    .unwrap();
    assert_eq!(d.sequences().len(), 1);
}

#[test]
fn keyboard_slots_are_unique() {
    let slot = KeySlot {
        key: "a".into(),
        modifiers: 8,
    };
    let d = run(
        &song(),
        SequenceCmd::SetKeyboardSlot {
            seq: SeqId(0),
            slot: Some(slot.clone()),
        },
    )
    .unwrap();
    assert!(matches!(
        run(
            &d,
            SequenceCmd::SetKeyboardSlot {
                seq: SeqId(1),
                slot: Some(slot.clone())
            }
        ),
        Err(ModelError::Invalid { .. })
    ));
    // Re-assigning the same slot to its owner is fine.
    assert!(
        run(
            &d,
            SequenceCmd::SetKeyboardSlot {
                seq: SeqId(0),
                slot: Some(slot)
            }
        )
        .is_ok()
    );
}

#[test]
fn tempo_meter_and_ranges_are_validated() {
    let d = song();
    let bad_tempo = TempoMap::constant(Bpm::whole(120)).unwrap();
    assert!(
        run(
            &d,
            SequenceCmd::SetTempo {
                seq: SeqId(0),
                tempo: bad_tempo
            }
        )
        .is_ok()
    );
    let ramp = TempoMap::new(vec![
        TempoPoint {
            tick: Tick(0),
            bpm: Bpm::whole(60),
            ramp: true,
        },
        TempoPoint {
            tick: Tick(PPQ * 8),
            bpm: Bpm::whole(180),
            ramp: false,
        },
    ])
    .unwrap();
    let d2 = run(
        &d,
        SequenceCmd::SetTempo {
            seq: SeqId(0),
            tempo: ramp.clone(),
        },
    )
    .unwrap();
    assert_eq!(d2.sequence(SeqId(0)).unwrap().tempo, ramp);
    let meter = MeterMap::new(vec![MeterEntry {
        tick: Tick(0),
        meter: Meter { num: 3, den: 4 },
        key: KeySig::default(),
    }])
    .unwrap();
    assert!(
        run(
            &d,
            SequenceCmd::SetMeter {
                seq: SeqId(0),
                meter
            }
        )
        .is_ok()
    );
    assert!(matches!(
        run(
            &d,
            SequenceCmd::SetStartOffset {
                seq: SeqId(0),
                offset: Tick(-1)
            }
        ),
        Err(ModelError::OutOfRange { .. })
    ));
    assert!(
        run(
            &d,
            SequenceCmd::SetStartOffset {
                seq: SeqId(0),
                offset: Tick(PPQ)
            }
        )
        .is_ok()
    );
    assert!(matches!(
        run(
            &d,
            SequenceCmd::SetLength {
                seq: SeqId(0),
                length: SeqLength::Locked(Tick(0))
            }
        ),
        Err(ModelError::OutOfRange { .. })
    ));
    assert!(matches!(
        run(
            &d,
            SequenceCmd::Rename {
                seq: SeqId(9),
                name: "x".into()
            }
        ),
        Err(ModelError::UnknownId(AnyId::Seq(SeqId(9))))
    ));
}

#[test]
fn command_names_are_stable() {
    assert_eq!(
        Command::Sequence(SequenceCmd::New {
            name: String::new()
        })
        .name(),
        "New Sequence"
    );
}

// ---- Slice s88 Task 8: a loop range per sequence ----

/// One bar of 4/4.
const BAR: i64 = PPQ * 4;

/// The demo song as format 12 wrote it.
fn demo() -> Document {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v12/demo.json");
    core_model::file::from_json(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn seq_named(d: &Document, name: &str) -> SeqId {
    d.sequences().values().find(|s| s.name == name).unwrap().id
}

fn loop_range(start: i64, end: i64) -> LoopRange {
    LoopRange {
        start: Tick(start),
        end: Tick(end),
    }
}

#[test]
fn set_loop_range_sets_and_clears_in_one_step() {
    let d = demo();
    let song = seq_named(&d, "Song");
    assert_eq!(d.sequence(song).unwrap().loop_range, None);
    let mut h = History::new(d.clone());
    let f = ViewFilter::default();
    let range = loop_range(2 * BAR, 4 * BAR);
    let set = Command::Sequence(SequenceCmd::SetLoopRange {
        seq: song,
        range: Some(range),
    });
    assert_eq!(set.name(), "Set Loop Range");
    h.execute(&set, &f).unwrap();
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(h.undo_label(), Some("Set Loop Range"));
    assert_eq!(h.doc().sequence(song).unwrap().loop_range, Some(range));
    let clear = Command::Sequence(SequenceCmd::SetLoopRange {
        seq: song,
        range: None,
    });
    h.execute(&clear, &f).unwrap();
    assert_eq!(h.undo_depth(), 2);
    assert_eq!(h.undo_label(), Some("Set Loop Range"));
    assert_eq!(h.doc().sequence(song).unwrap().loop_range, None);
    // Only that sequence changed.
    for s in d.sequences().values().filter(|s| s.id != song) {
        assert_eq!(h.doc().sequence(s.id).unwrap(), s);
    }
    h.undo().unwrap();
    assert_eq!(h.doc().sequence(song).unwrap().loop_range, Some(range));
    h.undo().unwrap();
    assert_eq!(h.doc().sequence(song).unwrap().loop_range, None);
    assert_eq!(h.doc(), &d);
}

#[test]
fn a_bad_loop_range_is_refused() {
    let d = song();
    for (start, end) in [(BAR, BAR), (2 * BAR, BAR), (-1, BAR), (0, MAX_TICKS + 1)] {
        let mut h = History::new(d.clone());
        let r = h.execute(
            &Command::Sequence(SequenceCmd::SetLoopRange {
                seq: SeqId(0),
                range: Some(loop_range(start, end)),
            }),
            &ViewFilter::default(),
        );
        assert_eq!(h.doc(), &d, "{start}..{end}");
        assert_eq!(h.undo_depth(), 0);
        assert!(
            matches!(
                r,
                Err(ModelError::OutOfRange {
                    field: "loop_range",
                    ..
                })
            ),
            "{start}..{end}: {r:?}"
        );
    }
    // The widest range there is, and an unknown sequence.
    let widest = run(
        &d,
        SequenceCmd::SetLoopRange {
            seq: SeqId(0),
            range: Some(loop_range(0, MAX_TICKS)),
        },
    )
    .unwrap();
    assert!(validate(&widest).is_empty(), "{:?}", validate(&widest));
    assert!(matches!(
        run(
            &d,
            SequenceCmd::SetLoopRange {
                seq: SeqId(9),
                range: None,
            }
        ),
        Err(ModelError::UnknownId(AnyId::Seq(SeqId(9))))
    ));
}

/// Task 9 fix round 1 (review Minor 1): a loop shorter than a 32nd note
/// is refused with a sentence, so a range of a few ticks cannot wrap many
/// times a block; a 32nd note is the shortest.
#[test]
fn a_loop_range_shorter_than_a_32nd_note_is_refused() {
    use core_model::sequence::{LOOP_TOO_SHORT, MIN_LOOP_TICKS};
    assert_eq!(MIN_LOOP_TICKS, core_model::time::PPQ / 8);
    let d = song();
    for len in [1, MIN_LOOP_TICKS - 1] {
        let r = run(
            &d,
            SequenceCmd::SetLoopRange {
                seq: SeqId(0),
                range: Some(loop_range(BAR, BAR + len)),
            },
        );
        match r {
            Err(ModelError::Invalid { reason }) => assert_eq!(reason, LOOP_TOO_SHORT),
            other => panic!("{len}: {other:?}"),
        }
    }
    let shortest = run(
        &d,
        SequenceCmd::SetLoopRange {
            seq: SeqId(0),
            range: Some(loop_range(BAR, BAR + MIN_LOOP_TICKS)),
        },
    )
    .unwrap();
    assert!(validate(&shortest).is_empty(), "{:?}", validate(&shortest));
}

#[test]
fn duplicate_sequence_keeps_the_loop_range() {
    let range = loop_range(BAR, 3 * BAR);
    let d = run(
        &song(),
        SequenceCmd::SetLoopRange {
            seq: SeqId(1),
            range: Some(range),
        },
    )
    .unwrap();
    let d = run(&d, SequenceCmd::Duplicate { seq: SeqId(1) }).unwrap();
    assert_eq!(d.sequence(SeqId(2)).unwrap().loop_range, Some(range));
    assert_eq!(d.sequence(SeqId(0)).unwrap().loop_range, None);
}
