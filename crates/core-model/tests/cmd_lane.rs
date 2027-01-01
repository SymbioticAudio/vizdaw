use core_model::ModelError;
use core_model::command::{Command, LaneCmd, SequenceCmd, apply};
use core_model::document::{DestKind, Destination, Document, DocumentRepr, Settings};
use core_model::ids::{AnyId, Counters, DestId, LaneId, OutputPathId, SeqId, TakeId};
use core_model::lane::QuantizeSpec;
use core_model::rules::validate;
use core_model::time::Tick;

fn run(d: &Document, c: LaneCmd) -> core_model::Result<Document> {
    apply(d, &Command::Lane(c)).map(|a| a.doc)
}

/// One destination (dest0) and one new sequence seq0 with lane0/take0.
fn base() -> Document {
    let d = Document::from_parts(DocumentRepr {
        settings: Settings::default(),
        instruments: vec![Destination {
            id: DestId(0),
            name: "Piano".into(),
            kind: DestKind::plugin("p"),
            default_patch: None,
            return_latency_ms: 0.0,
            midi_mix: Default::default(),
            mpe: None,
        }],
        outputs: vec![],
        media: vec![],
        sequences: vec![],
        mixer: None,
        counters: Counters {
            dest: 1,
            plugin: 1,
            ..Counters::default()
        },
    })
    .unwrap();
    apply(
        &d,
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc
}

fn lane_ids(d: &Document) -> Vec<LaneId> {
    d.sequence(SeqId(0))
        .unwrap()
        .lanes
        .iter()
        .map(|l| l.id)
        .collect()
}

#[test]
fn add_inserts_at_index_and_reorder_moves() {
    let d = run(
        &base(),
        LaneCmd::Add {
            seq: SeqId(0),
            name: "B".into(),
            index: None,
        },
    )
    .unwrap();
    let d = run(
        &d,
        LaneCmd::Add {
            seq: SeqId(0),
            name: "C".into(),
            index: Some(0),
        },
    )
    .unwrap();
    assert_eq!(lane_ids(&d), vec![LaneId(2), LaneId(0), LaneId(1)]);
    let d = run(
        &d,
        LaneCmd::Reorder {
            seq: SeqId(0),
            lane: LaneId(2),
            to: 99,
        },
    )
    .unwrap();
    assert_eq!(lane_ids(&d), vec![LaneId(0), LaneId(1), LaneId(2)]);
    assert!(validate(&d).is_empty());
}

#[test]
fn remove_reports_lane() {
    let a = apply(
        &base(),
        &Command::Lane(LaneCmd::Remove {
            seq: SeqId(0),
            lane: LaneId(0),
        }),
    )
    .unwrap();
    assert_eq!(a.report.removed, vec![AnyId::Lane(LaneId(0))]);
    assert!(lane_ids(&a.doc).is_empty());
    assert_eq!(
        Command::Lane(LaneCmd::Remove {
            seq: SeqId(0),
            lane: LaneId(0),
        })
        .name(),
        "Delete Track"
    );
}

#[test]
fn destination_and_output_must_exist() {
    let d = run(
        &base(),
        LaneCmd::SetDest {
            seq: SeqId(0),
            lane: LaneId(0),
            dest: Some(DestId(0)),
        },
    )
    .unwrap();
    assert_eq!(
        d.lane(SeqId(0), LaneId(0)).unwrap().midi_dest,
        Some(DestId(0))
    );
    assert_eq!(
        run(
            &d,
            LaneCmd::SetDest {
                seq: SeqId(0),
                lane: LaneId(0),
                dest: Some(DestId(7))
            }
        ),
        Err(ModelError::UnknownId(AnyId::Dest(DestId(7))))
    );
    assert_eq!(
        run(
            &d,
            LaneCmd::SetOutput {
                seq: SeqId(0),
                lane: LaneId(0),
                output: Some(OutputPathId(0))
            }
        ),
        Err(ModelError::UnknownId(AnyId::Output(OutputPathId(0))))
    );
}

#[test]
fn flags_change_only_given_values() {
    let d = run(
        &base(),
        LaneCmd::SetFlags {
            seq: SeqId(0),
            lane: LaneId(0),
            mute: Some(true),
            solo: None,
            arm: Some(true),
        },
    )
    .unwrap();
    let d = run(
        &d,
        LaneCmd::SetFlags {
            seq: SeqId(0),
            lane: LaneId(0),
            mute: None,
            solo: Some(true),
            arm: None,
        },
    )
    .unwrap();
    let l = d.lane(SeqId(0), LaneId(0)).unwrap();
    assert!(l.mute && l.solo && l.arm);
}

#[test]
fn length_quantize_and_shift_are_validated() {
    let id = (SeqId(0), LaneId(0));
    assert!(matches!(
        run(
            &base(),
            LaneCmd::SetLength {
                seq: id.0,
                lane: id.1,
                length: Some(Tick(0)),
                looped: true,
                locked: false
            }
        ),
        Err(ModelError::OutOfRange { .. })
    ));
    let d = run(
        &base(),
        LaneCmd::SetLength {
            seq: id.0,
            lane: id.1,
            length: Some(Tick(960)),
            looped: true,
            locked: true,
        },
    )
    .unwrap();
    let l = d.lane(id.0, id.1).unwrap();
    assert_eq!(
        (l.length, l.looped, l.length_locked),
        (Some(Tick(960)), true, true)
    );
    assert!(
        run(
            &d,
            LaneCmd::SetPlayQuantize {
                seq: id.0,
                lane: id.1,
                quantize: Some(QuantizeSpec::grid(Tick(0), 100))
            }
        )
        .is_err()
    );
    assert!(
        run(
            &d,
            LaneCmd::SetPlayQuantize {
                seq: id.0,
                lane: id.1,
                quantize: Some(QuantizeSpec::grid(Tick(960), 101))
            }
        )
        .is_err()
    );
    let d = run(
        &d,
        LaneCmd::SetPlayShift {
            seq: id.0,
            lane: id.1,
            shift: Tick(-30),
        },
    )
    .unwrap();
    assert_eq!(d.lane(id.0, id.1).unwrap().play_shift, Tick(-30));
}

#[test]
fn add_take_becomes_active_and_can_switch_back() {
    let d = run(
        &base(),
        LaneCmd::AddTake {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "Take 2".into(),
        },
    )
    .unwrap();
    let l = d.lane(SeqId(0), LaneId(0)).unwrap();
    assert_eq!(l.takes.len(), 2);
    assert_eq!(l.active_take, TakeId(1));
    let d = run(
        &d,
        LaneCmd::SetActiveTake {
            seq: SeqId(0),
            lane: LaneId(0),
            take: TakeId(0),
        },
    )
    .unwrap();
    assert_eq!(d.lane(SeqId(0), LaneId(0)).unwrap().active_take, TakeId(0));
    assert_eq!(
        run(
            &d,
            LaneCmd::SetActiveTake {
                seq: SeqId(0),
                lane: LaneId(0),
                take: TakeId(5)
            }
        ),
        Err(ModelError::UnknownId(AnyId::Take(TakeId(5))))
    );
}

fn note(tick: i64) -> core_model::event::EventSpec {
    use core_model::event::{EventBody, EventSpec};
    EventSpec::new(
        Tick(tick),
        EventBody::Note {
            pitch: 60,
            velocity: 100,
            release_velocity: 0,
            duration: Tick(10),
            attribute: None,
            per_note: Default::default(),
        },
    )
}

fn auto_point(tick: i64) -> core_model::event::EventSpec {
    use core_model::automation::AutomationTarget;
    use core_model::event::{EventBody, EventSpec};
    EventSpec::new(
        Tick(tick),
        EventBody::automation(AutomationTarget::VelocityScale(DestId(0)), 0.5),
    )
}

fn insert(d: &Document, lane: u64, events: Vec<core_model::event::EventSpec>) -> Document {
    use core_model::command::EventCmd;
    apply(
        d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(lane),
            events,
        }),
    )
    .unwrap()
    .doc
}

#[test]
fn duplicate_lane_copies_and_indexes_events() {
    use core_model::command::EventCmd;
    // lane0 is "Lane 1"; add B after it, then give lane0 two takes.
    let d = run(
        &base(),
        LaneCmd::Add {
            seq: SeqId(0),
            name: "B".into(),
            index: None,
        },
    )
    .unwrap();
    let d = insert(&d, 0, vec![note(0), note(100)]);
    let d = run(
        &d,
        LaneCmd::AddTake {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "Take 2".into(),
        },
    )
    .unwrap();
    let d = insert(&d, 0, vec![note(5)]);
    let d = run(
        &d,
        LaneCmd::SetFlags {
            seq: SeqId(0),
            lane: LaneId(0),
            mute: Some(true),
            solo: None,
            arm: Some(true),
        },
    )
    .unwrap();
    let before = d.clone();
    let a = apply(
        &d,
        &Command::Lane(LaneCmd::Duplicate {
            seq: SeqId(0),
            lane: LaneId(0),
        }),
    )
    .unwrap();
    let d = a.doc;
    let s = d.sequence(SeqId(0)).unwrap();
    let names: Vec<_> = s.lanes.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["Track 1", "Track 1 copy", "B"]);
    let (src, copy) = (&s.lanes[0], &s.lanes[1]);
    assert!(!copy.arm);
    assert!(copy.mute, "settings are copied");
    assert_eq!(src.takes.len(), copy.takes.len());
    let mut ids = std::collections::BTreeSet::new();
    for (a, b) in src.takes.iter().zip(copy.takes.iter()) {
        assert_eq!(a.events.len(), b.events.len());
        assert_ne!(a.id, b.id);
        assert!(ids.insert(format!("take{}", a.id.0)) && ids.insert(format!("take{}", b.id.0)));
        for e in a.events.values().chain(b.events.values()) {
            assert!(ids.insert(format!("ev{}", e.id.0)), "shared event id");
        }
    }
    assert_ne!(src.id, copy.id);
    assert_eq!(
        copy.active().unwrap().name,
        src.active().unwrap().name,
        "the active take carries over"
    );
    // The original is untouched.
    assert_eq!(before.sequence(SeqId(0)).unwrap().lanes[0], *src);
    for id in [
        AnyId::Lane(copy.id),
        AnyId::Take(copy.takes[0].id),
        AnyId::Take(copy.takes[1].id),
        AnyId::Event(copy.takes[0].events.values().next().unwrap().id),
    ] {
        assert!(a.report.created.contains(&id), "{id:?}");
    }
    // The copy is indexed: its event moves.
    let ev = copy.takes[0].events.values().next().unwrap().id;
    apply(
        &d,
        &Command::Event(EventCmd::Move {
            events: vec![ev],
            delta: Tick(7),
            to_lane: None,
        }),
    )
    .unwrap();
    assert!(validate(&d).is_empty());
}

#[test]
fn duplicate_lane_skips_automation_points() {
    let d = insert(
        &base(),
        0,
        vec![
            note(0),
            note(50),
            auto_point(0),
            auto_point(60),
            auto_point(120),
        ],
    );
    let d = run(
        &d,
        LaneCmd::Duplicate {
            seq: SeqId(0),
            lane: LaneId(0),
        },
    )
    .unwrap();
    let s = d.sequence(SeqId(0)).unwrap();
    let count = |l: &core_model::lane::Lane, auto: bool| {
        l.takes
            .iter()
            .flat_map(|t| t.events.values())
            .filter(|e| !matches!(e.body, core_model::event::EventBody::MidiRegion { .. }))
            .filter(|e| matches!(e.body, core_model::event::EventBody::Automation { .. }) == auto)
            .count()
    };
    assert_eq!(
        (count(&s.lanes[0], false), count(&s.lanes[0], true)),
        (2, 3)
    );
    assert_eq!(
        (count(&s.lanes[1], false), count(&s.lanes[1], true)),
        (2, 0)
    );
}

#[test]
fn duplicate_lane_refuses_a_return_lane() {
    use core_model::lane::{InputChannels, LaneInput};
    let d = base();
    // dest1: an external destination for the return to name.
    let d = apply(
        &d,
        &Command::Routing(core_model::command::RoutingCmd::AddDestination {
            name: "Hw".into(),
            kind: DestKind::MidiEndpoint {
                endpoint_ref: "hw".into(),
                group: 0,
                channel: 0,
            },
            default_patch: None,
        }),
    )
    .unwrap()
    .doc;
    let ext = *d
        .instruments()
        .iter()
        .find(|(_, x)| x.kind.is_external())
        .unwrap()
        .0;
    let d = run(
        &d,
        LaneCmd::SetInput {
            seq: SeqId(0),
            lane: LaneId(0),
            input: Some(LaneInput::Audio {
                channels: InputChannels::Mono(0),
                return_of: Some(ext),
            }),
        },
    )
    .unwrap();
    let err = run(
        &d,
        LaneCmd::Duplicate {
            seq: SeqId(0),
            lane: LaneId(0),
        },
    )
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        ModelError::invalid(
            "Duplicate Track does not copy a Track Synth return track: duplicate its MIDI track and run Track Synth again."
        )
        .to_string()
    );
    // Unknown ids are refused too.
    assert!(
        run(
            &d,
            LaneCmd::Duplicate {
                seq: SeqId(0),
                lane: LaneId(99)
            }
        )
        .is_err()
    );
    assert!(
        run(
            &d,
            LaneCmd::Duplicate {
                seq: SeqId(9),
                lane: LaneId(0)
            }
        )
        .is_err()
    );
}

#[test]
fn rename_refuses_a_blank_name() {
    let rename = |name: &str| {
        run(
            &base(),
            LaneCmd::Rename {
                seq: SeqId(0),
                lane: LaneId(0),
                name: name.into(),
            },
        )
    };
    for bad in [
        "",
        "   ",
        "a\u{7}b",
        "\t",
        "a\u{200B}b",
        "\u{FEFF}",
        "x\u{2060}",
        "\u{200D}",
    ] {
        assert!(rename(bad).is_err(), "{bad:?}");
    }
    let d = rename("  Bass ").unwrap();
    assert_eq!(d.sequence(SeqId(0)).unwrap().lanes[0].name, "Bass");
}

// Plan 5c-2 takes Task 1: rename and delete takes.

const T1: TakeId = TakeId(0);
const T2: TakeId = TakeId(1);
const T3: TakeId = TakeId(2);

/// "Keys" with two notes in Take 1, one in Take 2, and an empty, active
/// Take 3.
fn takes_doc() -> Document {
    let d = run(
        &base(),
        LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "Keys".into(),
        },
    )
    .unwrap();
    let d = insert(&d, 0, vec![note(0), note(480)]);
    let add = |d: &Document, name: &str| {
        run(
            d,
            LaneCmd::AddTake {
                seq: SeqId(0),
                lane: LaneId(0),
                name: name.into(),
            },
        )
        .unwrap()
    };
    let d = add(&d, "Take 2");
    let d = insert(&d, 0, vec![note(960)]);
    let d = add(&d, "Take 3");
    let l = d.lane(SeqId(0), LaneId(0)).unwrap();
    assert_eq!(l.active_take, T3);
    assert_eq!(l.takes.len(), 3);
    d
}

fn take_ids(d: &Document) -> Vec<TakeId> {
    d.lane(SeqId(0), LaneId(0))
        .unwrap()
        .takes
        .iter()
        .map(|t| t.id)
        .collect()
}

fn active(d: &Document) -> TakeId {
    d.lane(SeqId(0), LaneId(0)).unwrap().active_take
}

/// A take's events, without the MIDI regions its notes were drawn into.
fn take_events(d: &Document, take: TakeId) -> Vec<core_model::ids::EventId> {
    d.lane(SeqId(0), LaneId(0))
        .unwrap()
        .take(take)
        .unwrap()
        .events
        .values()
        .filter(|e| !matches!(e.body, core_model::event::EventBody::MidiRegion { .. }))
        .map(|e| e.id)
        .collect()
}

fn rename_take(take: TakeId, name: &str) -> LaneCmd {
    LaneCmd::RenameTake {
        seq: SeqId(0),
        lane: LaneId(0),
        take,
        name: name.into(),
    }
}

fn remove_take(take: TakeId) -> LaneCmd {
    LaneCmd::RemoveTake {
        seq: SeqId(0),
        lane: LaneId(0),
        take,
    }
}

fn choose_take(take: TakeId) -> LaneCmd {
    LaneCmd::SetActiveTake {
        seq: SeqId(0),
        lane: LaneId(0),
        take,
    }
}

#[test]
fn rename_take_checks_its_name() {
    let d = takes_doc();
    let renamed = run(&d, rename_take(T1, "  Verse ")).unwrap();
    let l = renamed.lane(SeqId(0), LaneId(0)).unwrap();
    assert_eq!(l.take(T1).unwrap().name, "Verse");
    assert_eq!(l.take(T2).unwrap().name, "Take 2");
    let before = d.clone();
    for bad in ["", "   ", "a\u{0}b", "a\u{200B}b"] {
        assert_eq!(
            run(&d, rename_take(T1, bad)),
            Err(ModelError::invalid(
                "a take name cannot be empty or hold control or zero-width characters"
            )),
            "{bad:?}"
        );
        assert_eq!(d, before);
    }
    assert_eq!(
        run(&d, rename_take(TakeId(99), "Verse")),
        Err(ModelError::UnknownId(AnyId::Take(TakeId(99))))
    );
}

#[test]
fn remove_take_unindexes_and_moves_the_active_take() {
    let d = takes_doc();
    let t1_events = take_events(&d, T1);
    let t2_events = take_events(&d, T2);
    assert_eq!((t1_events.len(), t2_events.len()), (2, 1));

    // Removing the active Take 3 makes the take before it active.
    let a = apply(&d, &Command::Lane(remove_take(T3))).unwrap();
    assert_eq!(take_ids(&a.doc), vec![T1, T2]);
    assert_eq!(active(&a.doc), T2);
    assert_eq!(a.report.removed, vec![AnyId::Take(T3)]);
    assert!(validate(&a.doc).is_empty());

    // Removing Take 1 while Take 2 plays leaves Take 2 playing.
    let b = apply(&a.doc, &Command::Lane(remove_take(T1))).unwrap();
    assert_eq!(take_ids(&b.doc), vec![T2]);
    assert_eq!(active(&b.doc), T2);
    for id in &t1_events {
        assert!(b.doc.locate(*id).is_err());
        assert!(b.report.removed.contains(&AnyId::Event(*id)));
    }
    assert!(b.report.removed.contains(&AnyId::Take(T1)));
    // Its events, its one MIDI region and the take.
    assert_eq!(b.report.removed.len(), t1_events.len() + 2);
    for id in &t2_events {
        assert!(b.doc.locate(*id).is_ok());
    }
    assert!(validate(&b.doc).is_empty());

    // With Take 1 playing, removing it makes the next take active.
    let d1 = run(&d, choose_take(T1)).unwrap();
    let c = apply(&d1, &Command::Lane(remove_take(T1))).unwrap();
    assert_eq!(take_ids(&c.doc), vec![T2, T3]);
    assert_eq!(active(&c.doc), T2);
    for id in &t1_events {
        assert!(c.doc.locate(*id).is_err());
        assert!(c.report.removed.contains(&AnyId::Event(*id)));
    }
    assert!(c.report.removed.contains(&AnyId::Take(T1)));
    assert!(validate(&c.doc).is_empty());

    // Removing Take 2 (not playing) takes its note out of the index.
    let e = apply(&d, &Command::Lane(remove_take(T2))).unwrap();
    assert_eq!(take_ids(&e.doc), vec![T1, T3]);
    assert_eq!(active(&e.doc), T3);
    for id in &t2_events {
        assert!(e.doc.locate(*id).is_err());
        assert!(e.report.removed.contains(&AnyId::Event(*id)));
    }
    assert!(validate(&e.doc).is_empty());
}

#[test]
fn remove_take_refuses_the_last_and_unknown() {
    let d = base();
    let before = d.clone();
    assert_eq!(
        run(&d, remove_take(T1)),
        Err(ModelError::invalid("a track keeps at least one take"))
    );
    assert_eq!(d, before);
    let d = takes_doc();
    let before = d.clone();
    assert_eq!(
        run(&d, remove_take(TakeId(99))),
        Err(ModelError::UnknownId(AnyId::Take(TakeId(99))))
    );
    assert_eq!(d, before);
}

#[test]
fn take_edits_undo_as_one_step_each() {
    use core_model::history::History;
    use core_model::selection::ViewFilter;
    let d = takes_doc();
    let t2_note = take_events(&d, T2)[0];
    let mut h = History::new(d);
    let depth = h.undo_depth();
    h.execute(&Command::Lane(remove_take(T2)), &ViewFilter::default())
        .unwrap();
    assert_eq!(h.undo_depth(), depth + 1);
    assert_eq!(h.undo_label(), Some("Delete Take"));
    assert_eq!(take_ids(h.doc()), vec![T1, T3]);
    assert!(h.doc().locate(t2_note).is_err());
    h.undo().unwrap();
    assert_eq!(take_ids(h.doc()), vec![T1, T2, T3]);
    assert_eq!(take_events(h.doc(), T2), vec![t2_note]);
    assert_eq!(h.doc().locate(t2_note).unwrap().take, T2);
    assert_eq!(active(h.doc()), T3);
    h.execute(
        &Command::Lane(rename_take(T2, "Chorus")),
        &ViewFilter::default(),
    )
    .unwrap();
    assert_eq!(h.undo_label(), Some("Rename Take"));
    h.undo().unwrap();
    assert_eq!(
        h.doc()
            .lane(SeqId(0), LaneId(0))
            .unwrap()
            .take(T2)
            .unwrap()
            .name,
        "Take 2"
    );
}

// Hide and lock, Task 3: the two flags and their commands.

const S0: SeqId = SeqId(0);

/// "Track 1" and "B" (lanes 0 and 1) in one sequence.
fn two_tracks() -> Document {
    let add = LaneCmd::Add {
        seq: S0,
        name: "B".into(),
        index: None,
    };
    run(&base(), add).unwrap()
}

fn hide(lanes: &[u64], hidden: bool) -> LaneCmd {
    LaneCmd::SetHidden {
        seq: S0,
        lanes: lanes.iter().copied().map(LaneId).collect(),
        hidden,
    }
}

fn lock(lanes: &[u64], locked: bool) -> LaneCmd {
    LaneCmd::SetLocked {
        seq: S0,
        lanes: lanes.iter().copied().map(LaneId).collect(),
        locked,
    }
}

fn arm(lane: u64, on: bool) -> LaneCmd {
    LaneCmd::SetFlags {
        seq: S0,
        lane: LaneId(lane),
        mute: None,
        solo: None,
        arm: Some(on),
    }
}

/// `(hidden, locked, arm)` of a lane of the first sequence.
fn flags(d: &Document, lane: u64) -> (bool, bool, bool) {
    let l = d.lane(S0, LaneId(lane)).unwrap();
    (l.hidden, l.locked, l.arm)
}

/// `cmd` on an armed track is one step named `label`, leaves the track as
/// `after`, and one undo brings the arm back.
fn disarms(cmd: LaneCmd, label: &str, after: (bool, bool, bool)) {
    use core_model::history::History;
    use core_model::selection::ViewFilter;
    let mut h = History::new(run(&base(), arm(0, true)).unwrap());
    let depth = h.undo_depth();
    h.execute(&Command::Lane(cmd), &ViewFilter::default())
        .unwrap();
    assert_eq!(flags(h.doc(), 0), after);
    assert_eq!(h.undo_depth(), depth + 1);
    assert_eq!(h.undo_label(), Some(label));
    h.undo().unwrap();
    assert_eq!(flags(h.doc(), 0), (false, false, true));
}

#[test]
fn hiding_disarms() {
    disarms(hide(&[0], true), "Hide Track", (true, false, false));
}

#[test]
fn locking_disarms() {
    disarms(lock(&[0], true), "Lock Track", (false, true, false));
}

#[test]
fn showing_and_unlocking_leave_the_arm() {
    assert_eq!(Command::Lane(hide(&[0], false)).name(), "Show Track");
    assert_eq!(Command::Lane(lock(&[0], false)).name(), "Unlock Track");
    let d = run(&base(), arm(0, true)).unwrap();
    let d = run(&d, hide(&[0], false)).unwrap();
    let d = run(&d, lock(&[0], false)).unwrap();
    assert_eq!(flags(&d, 0), (false, false, true));
    let d = run(&run(&base(), hide(&[0], true)).unwrap(), lock(&[0], true)).unwrap();
    assert_eq!(flags(&d, 0), (true, true, false));
    let d = run(&d, hide(&[0], false)).unwrap();
    assert_eq!(flags(&d, 0), (false, true, false));
    let d = run(&d, lock(&[0], false)).unwrap();
    assert_eq!(flags(&d, 0), (false, false, false));
}

#[test]
fn arming_a_hidden_track_shows_it() {
    let hidden = run(&base(), hide(&[0], true)).unwrap();
    let d = run(&hidden, arm(0, true)).unwrap();
    assert_eq!(flags(&d, 0), (false, false, true));
    // Neither disarming nor muting and soloing it does.
    let d = run(&hidden, arm(0, false)).unwrap();
    assert!(flags(&d, 0).0);
    let mute = LaneCmd::SetFlags {
        seq: S0,
        lane: LaneId(0),
        mute: Some(true),
        solo: Some(true),
        arm: None,
    };
    let d = run(&hidden, mute).unwrap();
    assert!(flags(&d, 0).0);
}

#[test]
fn track_synth_shows_the_tracks_it_arms() {
    use core_model::command::RoutingCmd;
    use core_model::lane::InputChannels;
    let synth = RoutingCmd::AddDestination {
        name: "Hw".into(),
        kind: DestKind::MidiEndpoint {
            endpoint_ref: "hw".into(),
            group: 0,
            channel: 0,
        },
        default_patch: None,
    };
    let d = apply(&base(), &Command::Routing(synth)).unwrap().doc;
    let dest = d.instruments().values().find(|x| x.kind.is_external());
    let to_synth = LaneCmd::SetDest {
        seq: S0,
        lane: LaneId(0),
        dest: Some(dest.unwrap().id),
    };
    let d = run(&d, to_synth).unwrap();
    let track = |arm_midi| LaneCmd::TrackSynth {
        seq: S0,
        lane: LaneId(0),
        channels: InputChannels::Stereo(0),
        arm_midi,
    };
    // The first run makes the return track; both are then hidden.
    let d = run(&d, track(false)).unwrap();
    let audio = lane_ids(&d)[1].0;
    let d = run(&d, hide(&[0, audio], true)).unwrap();
    // Only the return track is armed, so only it comes back.
    let one = run(&d, track(false)).unwrap();
    assert_eq!(flags(&one, audio), (false, false, true));
    assert_eq!(flags(&one, 0), (true, false, false));
    let both = run(&d, track(true)).unwrap();
    assert_eq!(flags(&both, audio), (false, false, true));
    assert_eq!(flags(&both, 0), (false, false, true));
}

#[test]
fn several_tracks_are_one_step() {
    use core_model::history::History;
    use core_model::selection::ViewFilter;
    let start = two_tracks();
    for cmd in [hide(&[0, 1], true), lock(&[0, 1], true)] {
        let mut h = History::new(start.clone());
        h.execute(&Command::Lane(cmd.clone()), &ViewFilter::default())
            .unwrap();
        let hiding = matches!(cmd, LaneCmd::SetHidden { .. });
        for lane in [0, 1] {
            assert_eq!(flags(h.doc(), lane), (hiding, !hiding, false));
        }
        assert_eq!(h.undo_depth(), 1);
        h.undo().unwrap();
        assert_eq!(*h.doc(), start);
    }
}

#[test]
fn an_unknown_track_changes_none() {
    let start = two_tracks();
    let d = start.clone();
    let unknown = Err(ModelError::UnknownId(AnyId::Lane(LaneId(9))));
    assert_eq!(run(&d, hide(&[0, 9, 1], true)), unknown);
    assert_eq!(run(&d, lock(&[0, 9, 1], true)), unknown);
    assert_eq!(d, start);
}

#[test]
fn an_empty_list_is_refused() {
    let d = base();
    for cmd in [hide(&[], true), hide(&[], false), lock(&[], true)] {
        let refused = run(&d, cmd);
        assert!(matches!(refused, Err(ModelError::Invalid { .. })));
    }
}

#[test]
fn a_duplicated_track_is_unlocked_and_visible() {
    let d = run(&base(), hide(&[0], true)).unwrap();
    let d = run(&d, lock(&[0], true)).unwrap();
    let copy = LaneCmd::Duplicate {
        seq: S0,
        lane: LaneId(0),
    };
    let d = run(&d, copy).unwrap();
    let made = lane_ids(&d)[1].0;
    assert_eq!(flags(&d, made), (false, false, false));
    assert_eq!(flags(&d, 0), (true, true, false));
}

#[test]
fn a_duplicated_sequence_keeps_both_flags() {
    let d = run(&two_tracks(), hide(&[0], true)).unwrap();
    let d = run(&d, lock(&[1], true)).unwrap();
    let copy = Command::Sequence(SequenceCmd::Duplicate { seq: S0 });
    let d = apply(&d, &copy).unwrap().doc;
    let copy = d.sequences().values().find(|s| s.id != S0).unwrap();
    let kept: Vec<_> = copy.lanes.iter().map(|l| (l.hidden, l.locked)).collect();
    assert_eq!(kept, [(true, false), (false, true)]);
}

#[test]
fn a_locked_track_is_named_in_its_refusal() {
    let e = ModelError::TrackLocked {
        name: "Bass".into(),
    };
    assert_eq!(e.to_string(), "Bass is locked. Nothing was changed.");
}
