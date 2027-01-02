//! MIDI regions at the FFI (slice midi-regions Task 8): rows name their
//! owner, each MIDI or audio region is one arrangement block, only loose
//! events group by the block rule, automation is in no block, and
//! `RegionEdit` maps onto the core's `RegionCmd`.

use core_engine::fixtures::{Builder, Q};
use core_model::automation::AutomationTarget;
use core_model::command::{Command, RegionCmd};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{EventBody, EventSpec, Fade, LoopCount};
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::time::Tick;
use std::collections::BTreeSet;
use vizdaw_ffi::edit::to_command;
use vizdaw_ffi::{
    BlockKind, BlockRow, BlockRule, EditCommand, EventEdit, EventKindRow, EventRow, LaneRef,
    RegionEdit, Session, VizError,
};

const BAR: i64 = 4 * Q;
const RULES: [BlockRule; 3] = [
    BlockRule::SilenceGap { ticks: 4 * Q },
    BlockRule::FixedBars { bars: 1 },
    BlockRule::WholeLane,
];

fn note(tick: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(60, 0x8000, Tick(Q)))
}

fn created_events(r: &core_model::command::Report) -> Vec<EventId> {
    r.created
        .iter()
        .filter_map(|id| match id {
            core_model::ids::AnyId::Event(e) => Some(*e),
            _ => None,
        })
        .collect()
}

/// Inserts a MIDI region `[tick, tick + length)` owning `events`; returns
/// the region's id, then its events' ids.
fn region(
    b: &mut Builder,
    seq: SeqId,
    lane: LaneId,
    tick: i64,
    length: i64,
    name: Option<&str>,
    events: Vec<EventSpec>,
) -> (EventId, Vec<EventId>) {
    let r = b
        .run(Command::Region(RegionCmd::Insert {
            seq,
            lane,
            tick: Tick(tick),
            length: Tick(length),
            name: name.map(str::to_owned),
            events,
        }))
        .unwrap();
    let doc = b.doc();
    let ids = created_events(&r);
    let reg = *ids
        .iter()
        .find(|id| {
            matches!(
                doc.event(**id).unwrap().0.body,
                EventBody::MidiRegion { .. }
            )
        })
        .unwrap();
    let mut owned: Vec<EventId> = ids.into_iter().filter(|id| *id != reg).collect();
    owned.sort_by_key(|id| doc.event(*id).unwrap().0.tick);
    (reg, owned)
}

/// `doc` with the regions `drop` removed and their events made loose, as
/// in an unmigrated song; with `fill`'s loop count set to Fill.
fn edit_repr(doc: &Document, drop: &[EventId], fill: Option<EventId>) -> Document {
    let drop: BTreeSet<EventId> = drop.iter().copied().collect();
    let mut repr = DocumentRepr::from(doc.clone());
    for s in &mut repr.sequences {
        for lane in s.lanes.iter_mut() {
            for take in lane.takes.iter_mut() {
                let keys: Vec<_> = take.events.keys().copied().collect();
                for k in keys {
                    if drop.contains(&k.1) {
                        take.events.remove(&k);
                    } else if let Some(e) = take.events.get_mut(&k) {
                        if e.region.is_some_and(|o| drop.contains(&o)) {
                            e.region = None;
                        }
                        if Some(e.id) == fill
                            && let EventBody::MidiRegion { loop_count, .. } = &mut e.body
                        {
                            *loop_count = LoopCount::Fill;
                        }
                    }
                }
            }
        }
    }
    Document::from_parts(repr).unwrap()
}

/// A MIDI track holding region `r1` `[0, BAR)` with two notes, a muted
/// region `r2` "Verse" `[BAR, 2·BAR)` that loops until the next region,
/// an automation point at 2·BAR, and loose notes at 4·BAR, 4·BAR + Q and
/// 8·BAR.
struct Midi {
    doc: Document,
    seq: SeqId,
    lane: LaneId,
    r1: EventId,
    r1_notes: Vec<EventId>,
    r2: EventId,
    point: EventId,
    loose: Vec<EventId>,
}

fn midi() -> Midi {
    let mut b = Builder::new();
    let d = b.dest("Piano", "builtin:synth", 0).unwrap();
    let bus = b.bus("Bus").unwrap();
    let (seq, lane) = b.sequence("S", "L", Some(d)).unwrap();
    let (r1, r1_notes) = region(&mut b, seq, lane, 0, BAR, None, vec![note(0), note(Q)]);
    let (r2, _) = region(&mut b, seq, lane, BAR, BAR, Some("Verse"), vec![]);
    b.run(Command::Event(core_model::command::EventCmd::SetMute {
        events: vec![r2],
        mute: true,
    }))
    .unwrap();
    let point = b
        .event(
            seq,
            lane,
            2 * BAR,
            EventBody::automation(AutomationTarget::StripFader(bus), 0.5),
        )
        .unwrap();
    let (r3, loose) = region(
        &mut b,
        seq,
        lane,
        4 * BAR,
        5 * BAR,
        None,
        vec![note(4 * BAR), note(4 * BAR + Q), note(8 * BAR)],
    );
    let doc = edit_repr(&b.finish(), &[r3], Some(r2));
    Midi {
        doc,
        seq,
        lane,
        r1,
        r1_notes,
        r2,
        point,
        loose,
    }
}

fn blocks(doc: &Document, seq: SeqId, lane: LaneId, rule: BlockRule) -> Vec<BlockRow> {
    Session::from_document(doc.clone())
        .unwrap()
        .blocks(seq.0, lane.0, rule)
        .unwrap()
}

#[test]
fn each_region_is_one_block_and_loose_events_still_group() {
    let m = midi();
    let got = blocks(&m.doc, m.seq, m.lane, RULES[0]);
    let want = vec![
        BlockRow {
            start: 0,
            end: BAR,
            kind: BlockKind::MidiRegion,
            events: vec![m.r1.0],
            label: None,
            ref_seq: None,
            muted: false,
            region: Some(m.r1.0),
            loops: 1,
            name: None,
            pattern: false,
        },
        BlockRow {
            start: BAR,
            end: 2 * BAR,
            kind: BlockKind::MidiRegion,
            events: vec![m.r2.0],
            label: None,
            ref_seq: None,
            muted: true,
            region: Some(m.r2.0),
            loops: 0,
            name: Some("Verse".into()),
            pattern: false,
        },
        BlockRow {
            start: 4 * BAR,
            end: 4 * BAR + 2 * Q,
            kind: BlockKind::Events,
            events: vec![m.loose[0].0, m.loose[1].0],
            label: None,
            ref_seq: None,
            muted: false,
            region: None,
            loops: 1,
            name: None,
            pattern: false,
        },
        BlockRow {
            start: 8 * BAR,
            end: 8 * BAR + Q,
            kind: BlockKind::Events,
            events: vec![m.loose[2].0],
            label: None,
            ref_seq: None,
            muted: false,
            region: None,
            loops: 1,
            name: None,
            pattern: false,
        },
    ];
    assert_eq!(got, want);
    // The rule changes only how the loose events group.
    let whole = blocks(&m.doc, m.seq, m.lane, BlockRule::WholeLane);
    assert_eq!(whole[..2], want[..2]);
    assert_eq!(whole.len(), 3);
    assert_eq!(whole[2].kind, BlockKind::Events);
    assert_eq!(
        whole[2].events,
        m.loose.iter().map(|e| e.0).collect::<Vec<_>>()
    );
    // A region's notes are in no block of their own.
    for rule in RULES {
        let all: Vec<u64> = blocks(&m.doc, m.seq, m.lane, rule)
            .iter()
            .flat_map(|b| b.events.clone())
            .collect();
        assert!(m.r1_notes.iter().all(|n| !all.contains(&n.0)), "{rule:?}");
    }
}

#[test]
fn audio_regions_are_their_own_blocks() {
    let mut b = Builder::new();
    let (seq, lane) = b.sequence("S", "A", None).unwrap();
    let media = b.media("Media/tone.caf", 48_000, 1).unwrap();
    let a = b
        .region(
            seq,
            lane,
            0,
            media,
            0,
            48_000,
            0.0,
            Fade::default(),
            Fade::default(),
        )
        .unwrap();
    // Close enough that the silence-gap rule would have joined them.
    let tick_b = {
        let doc = b.doc();
        let rows = vizdaw_ffi::events::lane_events(doc, seq, lane, 0)
            .unwrap()
            .events;
        rows[0].duration + 10
    };
    let c = b
        .region(
            seq,
            lane,
            tick_b,
            media,
            0,
            24_000,
            0.0,
            Fade::default(),
            Fade::default(),
        )
        .unwrap();
    b.run(Command::Region(RegionCmd::SetName {
        region: c,
        name: Some("Tail".into()),
    }))
    .unwrap();
    let doc = b.finish();
    let rows = vizdaw_ffi::events::lane_events(&doc, seq, lane, 0)
        .unwrap()
        .events;
    for rule in RULES {
        let got = blocks(&doc, seq, lane, rule);
        let want: Vec<BlockRow> = rows
            .iter()
            .map(|r| BlockRow {
                start: r.tick,
                end: r.tick + r.duration,
                kind: BlockKind::AudioRegion,
                events: vec![r.id],
                label: None,
                ref_seq: None,
                muted: false,
                region: Some(r.id),
                loops: 1,
                name: r.region_name.clone(),
                pattern: false,
            })
            .collect();
        assert_eq!(got, want, "{rule:?}");
        assert_eq!(got[0].events, vec![a.0]);
        assert_eq!(got[1].events, vec![c.0]);
        assert_eq!(got[1].name.as_deref(), Some("Tail"));
    }
}

#[test]
fn automation_points_are_in_no_block() {
    let m = midi();
    for rule in RULES {
        let all: Vec<u64> = blocks(&m.doc, m.seq, m.lane, rule)
            .iter()
            .flat_map(|b| b.events.clone())
            .collect();
        assert!(!all.contains(&m.point.0), "{rule:?}");
    }
    // A track of automation only has no blocks.
    let mut b = Builder::new();
    let bus = b.bus("Bus").unwrap();
    let (seq, lane) = b.sequence("S", "L", None).unwrap();
    for t in [0, Q, 2 * BAR] {
        b.event(
            seq,
            lane,
            t,
            EventBody::automation(AutomationTarget::StripFader(bus), 0.25),
        )
        .unwrap();
    }
    let doc = b.finish();
    for rule in RULES {
        assert_eq!(blocks(&doc, seq, lane, rule), vec![], "{rule:?}");
    }
}

#[test]
fn rows_name_their_owner() {
    let m = midi();
    let rows = Session::from_document(m.doc.clone())
        .unwrap()
        .lane_events(m.seq.0, m.lane.0)
        .unwrap()
        .events;
    let owner = |id: EventId| rows.iter().find(|r| r.id == id.0).unwrap().region;
    for n in &m.r1_notes {
        assert_eq!(owner(*n), Some(m.r1.0));
    }
    for e in m.loose.iter().chain([&m.r1, &m.r2, &m.point]) {
        assert_eq!(owner(*e), None, "{e:?}");
    }
    // A blank row names no owner, and an insert ignores the field.
    assert_eq!(EventRow::blank(1, 0, EventKindRow::Note).region, None);
    let row = EventRow {
        region: Some(m.r1.0),
        pitch: 60,
        velocity: 0x8000,
        duration: Q,
        ..EventRow::blank(0, 0, EventKindRow::Note)
    };
    assert_eq!(
        vizdaw_ffi::events::spec(&row).unwrap(),
        vizdaw_ffi::events::spec(&EventRow {
            region: None,
            ..row
        })
        .unwrap()
    );
}

fn region_cmd(edit: RegionEdit) -> Command {
    to_command(&EditCommand::Region { edit }).unwrap()
}

#[test]
fn region_edit_round_trips_to_region_cmd() {
    let row = EventRow {
        pitch: 62,
        velocity: 0x8000,
        duration: Q,
        ..EventRow::blank(0, Q, EventKindRow::Note)
    };
    assert_eq!(
        region_cmd(RegionEdit::Insert {
            seq: 3,
            lane: 4,
            tick: BAR,
            length: 2 * BAR,
            name: Some("Intro".into()),
            events: vec![row.clone()],
        }),
        Command::Region(RegionCmd::Insert {
            seq: SeqId(3),
            lane: LaneId(4),
            tick: Tick(BAR),
            length: Tick(2 * BAR),
            name: Some("Intro".into()),
            events: vec![EventSpec::new(
                Tick(Q),
                EventBody::note(62, 0x8000, Tick(Q))
            )],
        })
    );
    let to = Some(LaneRef { seq: 3, lane: 5 });
    assert_eq!(
        region_cmd(RegionEdit::Move {
            regions: vec![7, 8],
            delta: -Q,
            to_lane: to,
        }),
        Command::Region(RegionCmd::Move {
            regions: vec![EventId(7), EventId(8)],
            delta: Tick(-Q),
            to_lane: Some((SeqId(3), LaneId(5))),
        })
    );
    assert_eq!(
        region_cmd(RegionEdit::Move {
            regions: vec![7],
            delta: Q,
            to_lane: None,
        }),
        Command::Region(RegionCmd::Move {
            regions: vec![EventId(7)],
            delta: Tick(Q),
            to_lane: None,
        })
    );
    assert_eq!(
        region_cmd(RegionEdit::Copy {
            regions: vec![9],
            delta: BAR,
            to_lane: to,
        }),
        Command::Region(RegionCmd::Copy {
            regions: vec![EventId(9)],
            delta: Tick(BAR),
            to_lane: Some((SeqId(3), LaneId(5))),
        })
    );
    assert_eq!(
        region_cmd(RegionEdit::Trim {
            region: 7,
            start: Q,
            length: 3 * Q,
        }),
        Command::Region(RegionCmd::Trim {
            region: EventId(7),
            start: Tick(Q),
            length: Tick(3 * Q),
        })
    );
    assert_eq!(
        region_cmd(RegionEdit::Split {
            regions: vec![7, 9],
            at: 2 * Q,
        }),
        Command::Region(RegionCmd::Split {
            regions: vec![EventId(7), EventId(9)],
            at: Tick(2 * Q),
        })
    );
    assert_eq!(
        region_cmd(RegionEdit::SplitEvery {
            region: 7,
            every: Q,
        }),
        Command::Region(RegionCmd::SplitEvery {
            region: EventId(7),
            every: Tick(Q),
        })
    );
    assert_eq!(
        region_cmd(RegionEdit::SetName {
            region: 7,
            name: Some("Chorus".into()),
        }),
        Command::Region(RegionCmd::SetName {
            region: EventId(7),
            name: Some("Chorus".into()),
        })
    );
    assert_eq!(
        region_cmd(RegionEdit::SetName {
            region: 7,
            name: None,
        }),
        Command::Region(RegionCmd::SetName {
            region: EventId(7),
            name: None,
        })
    );
    // Loop: 0 is until the next region, 1 is off.
    for (loops, loop_count) in [
        (0, LoopCount::Fill),
        (1, LoopCount::Count(1)),
        (4, LoopCount::Count(4)),
    ] {
        assert_eq!(
            region_cmd(RegionEdit::SetLoop {
                regions: vec![7, 8],
                loops,
            }),
            Command::Region(RegionCmd::SetLoop {
                regions: vec![EventId(7), EventId(8)],
                loop_count,
            })
        );
    }
    // A row that is no event refuses the insert.
    let bad = EventRow {
        value: i64::MAX,
        ..EventRow::blank(0, 0, EventKindRow::Cc)
    };
    assert!(matches!(
        to_command(&EditCommand::Region {
            edit: RegionEdit::Insert {
                seq: 3,
                lane: 4,
                tick: 0,
                length: BAR,
                name: None,
                events: vec![bad],
            },
        }),
        Err(VizError::Model { .. })
    ));
}

/// A song with a MIDI track holding one region and an audio track holding
/// one audio region.
fn two_kinds() -> (Document, SeqId, LaneId, LaneId, EventId, EventId) {
    let mut b = Builder::new();
    let d = b.dest("Piano", "builtin:synth", 0).unwrap();
    let (seq, midi) = b.sequence("S", "M", Some(d)).unwrap();
    let audio = b.lane(seq, "A", None).unwrap();
    let media = b.media("Media/tone.caf", 48_000, 1).unwrap();
    let clip = b
        .region(
            seq,
            audio,
            0,
            media,
            0,
            48_000,
            0.0,
            Fade::default(),
            Fade::default(),
        )
        .unwrap();
    let (reg, _) = region(&mut b, seq, midi, 0, BAR, None, vec![note(0)]);
    (b.finish(), seq, midi, audio, reg, clip)
}

#[test]
fn a_region_edit_runs_and_undoes_through_the_session() {
    let (doc, seq, midi, _, reg, _) = two_kinds();
    let s = Session::from_document(doc).unwrap();
    let before = s.lane_events(seq.0, midi.0).unwrap().events;
    s.edit(
        EditCommand::Region {
            edit: RegionEdit::Split {
                regions: vec![reg.0],
                at: 2 * Q,
            },
        },
        None,
    )
    .unwrap();
    let regions = |s: &Session| {
        s.blocks(seq.0, midi.0, RULES[0])
            .unwrap()
            .iter()
            .map(|b| (b.kind, b.start, b.end))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        regions(&s),
        [
            (BlockKind::MidiRegion, 0, 2 * Q),
            (BlockKind::MidiRegion, 2 * Q, BAR)
        ]
    );
    s.undo().unwrap();
    assert_eq!(s.lane_events(seq.0, midi.0).unwrap().events, before);
    assert_eq!(regions(&s), [(BlockKind::MidiRegion, 0, BAR)]);
}

#[test]
fn a_region_moved_onto_a_track_of_the_other_kind_is_refused_in_words() {
    let (doc, seq, midi, audio, reg, clip) = two_kinds();
    let s = Session::from_document(doc).unwrap();
    let to = |lane: LaneId| {
        Some(LaneRef {
            seq: seq.0,
            lane: lane.0,
        })
    };
    let words = |r: Result<_, VizError>| match r {
        Err(VizError::Model { message }) => message,
        other => panic!("not refused: {other:?}"),
    };
    let before = (
        s.lane_events(seq.0, midi.0).unwrap().events,
        s.lane_events(seq.0, audio.0).unwrap().events,
    );
    for edit in [
        RegionEdit::Move {
            regions: vec![reg.0],
            delta: 0,
            to_lane: to(audio),
        },
        RegionEdit::Copy {
            regions: vec![reg.0],
            delta: BAR,
            to_lane: to(audio),
        },
    ] {
        assert_eq!(
            words(s.edit(EditCommand::Region { edit }, None)),
            vizdaw_ffi::tracks::MIDI_ON_AUDIO
        );
    }
    for edit in [
        RegionEdit::Move {
            regions: vec![clip.0],
            delta: 0,
            to_lane: to(midi),
        },
        RegionEdit::Copy {
            regions: vec![clip.0],
            delta: BAR,
            to_lane: to(midi),
        },
    ] {
        assert_eq!(
            words(s.edit(EditCommand::Region { edit }, None)),
            vizdaw_ffi::tracks::AUDIO_ON_MIDI
        );
    }
    assert_eq!(
        (
            s.lane_events(seq.0, midi.0).unwrap().events,
            s.lane_events(seq.0, audio.0).unwrap().events,
        ),
        before
    );
}

#[test]
fn has_loose_events_turns_false_once_everything_is_owned() {
    let m = midi();
    assert!(vizdaw_ffi::blocks::has_loose_events(&m.doc, m.seq));
    assert!(!vizdaw_ffi::blocks::has_loose_events(&m.doc, SeqId(999)));
    let s = Session::from_document(m.doc.clone()).unwrap();
    assert!(s.has_loose_events(m.seq.0));
    // Moving the loose notes homes them in regions.
    s.edit(
        EditCommand::Event {
            edit: EventEdit::Move {
                events: m.loose.iter().map(|e| e.0).collect(),
                delta: Q,
                to_lane: None,
            },
        },
        None,
    )
    .unwrap();
    assert!(!s.has_loose_events(m.seq.0));
    assert!(
        s.lane_events(m.seq.0, m.lane.0)
            .unwrap()
            .events
            .iter()
            .filter(|r| r.kind == EventKindRow::Note)
            .all(|r| r.region.is_some())
    );
    // Undo brings the loose notes back.
    s.undo().unwrap();
    assert!(s.has_loose_events(m.seq.0));
    // A song of regions only, and an unknown one, have none.
    let (doc, seq, ..) = two_kinds();
    let s = Session::from_document(doc).unwrap();
    assert!(!s.has_loose_events(seq.0));
    assert!(!s.has_loose_events(999));
}

// Task 9 fix round 1: Select All, then ⌥-drag (or drag) of a box onto
// another track carries every selected block of its track. A region with
// a reference (or with loose events, as an old song has them) copies as
// one Region Copy and moves as one Event Move: every note lands, the
// original is unchanged (for a copy), and one undo restores it.

/// Track L of S holds region `[0, BAR)` with notes at 0 and Q and a
/// reference to "Beat" at 2·BAR; with `loose`, also notes at 4·BAR and
/// 4·BAR + Q that no region owns. Track "Other" is an empty MIDI track.
fn mixed(loose: bool) -> (Document, SeqId, LaneId, LaneId) {
    let mut b = Builder::new();
    let d = b.dest("Piano", "builtin:synth", 0).unwrap();
    let (beat, _) = b.sequence("Beat", "Drums", Some(d)).unwrap();
    let (seq, lane) = b.sequence("S", "L", Some(d)).unwrap();
    let other = b.lane(seq, "Other", Some(d)).unwrap();
    region(&mut b, seq, lane, 0, BAR, None, vec![note(0), note(Q)]);
    b.reference(seq, lane, 2 * BAR, beat, 1, 0).unwrap();
    let (r3, _) = region(
        &mut b,
        seq,
        lane,
        4 * BAR,
        BAR,
        None,
        vec![note(4 * BAR), note(4 * BAR + Q)],
    );
    let doc = b.finish();
    let doc = if loose {
        edit_repr(&doc, &[r3], None)
    } else {
        edit_repr(&doc, &[], None)
    };
    (doc, seq, lane, other)
}

/// Every event of every block of `lane` (what Select All selects there).
fn select_all(s: &Session, seq: SeqId, lane: LaneId) -> Vec<u64> {
    s.blocks(seq.0, lane.0, RULES[0])
        .unwrap()
        .into_iter()
        .flat_map(|b| b.events)
        .collect()
}

/// `lane`'s notes as ticks, its references and its MIDI regions.
fn summary(s: &Session, seq: SeqId, lane: LaneId) -> (Vec<i64>, usize, usize) {
    let rows = s.lane_events(seq.0, lane.0).unwrap().events;
    let count = |k| rows.iter().filter(|r| r.kind == k).count();
    let mut notes: Vec<i64> = rows
        .iter()
        .filter(|r| r.kind == EventKindRow::Note)
        .map(|r| r.tick)
        .collect();
    notes.sort_unstable();
    (
        notes,
        count(EventKindRow::Reference),
        count(EventKindRow::MidiRegion),
    )
}

/// Runs `edit` (built from Select All's events of L) through the session:
/// the target gets `notes` and one reference; one undo restores both
/// tracks.
fn carries_everything(
    loose: bool,
    edit: impl Fn(Vec<u64>, LaneRef) -> EditCommand,
    notes: &[i64],
    source_kept: bool,
) {
    let (doc, seq, lane, other) = mixed(loose);
    let s = Session::from_document(doc).unwrap();
    let before = (
        s.lane_events(seq.0, lane.0).unwrap().events,
        s.lane_events(seq.0, other.0).unwrap().events,
    );
    let ids = select_all(&s, seq, lane);
    let to = LaneRef {
        seq: seq.0,
        lane: other.0,
    };
    s.edit(edit(ids, to), None).unwrap();
    let (got, references, _) = summary(&s, seq, other);
    assert_eq!(got, notes, "loose {loose}: every note lands");
    assert_eq!(references, 1);
    let (left, left_refs, _) = summary(&s, seq, lane);
    if source_kept {
        assert_eq!(s.lane_events(seq.0, lane.0).unwrap().events, before.0);
    } else {
        assert!(left.is_empty() && left_refs == 0, "{left:?}");
    }
    s.undo().unwrap();
    assert_eq!(
        (
            s.lane_events(seq.0, lane.0).unwrap().events,
            s.lane_events(seq.0, other.0).unwrap().events,
        ),
        before,
        "one undo restores both tracks"
    );
}

#[test]
fn select_all_then_option_drag_copies_every_note_of_a_region_and_a_reference() {
    let copy = |regions: Vec<u64>, to: LaneRef| EditCommand::Region {
        edit: RegionEdit::Copy {
            regions,
            delta: BAR,
            to_lane: Some(to),
        },
    };
    let notes = [BAR, BAR + Q, 5 * BAR, 5 * BAR + Q];
    carries_everything(false, copy, &notes, true);
}

#[test]
fn select_all_then_drag_moves_every_note_of_a_region_and_a_reference() {
    let mv = |events: Vec<u64>, to: LaneRef| EditCommand::Event {
        edit: EventEdit::Move {
            events,
            delta: BAR,
            to_lane: Some(to),
        },
    };
    let notes = [BAR, BAR + Q, 5 * BAR, 5 * BAR + Q];
    carries_everything(false, mv, &notes, false);
}

#[test]
fn a_region_with_loose_notes_copies_and_moves_every_note() {
    let notes = [BAR, BAR + Q, 5 * BAR, 5 * BAR + Q];
    carries_everything(
        true,
        |regions, to| EditCommand::Region {
            edit: RegionEdit::Copy {
                regions,
                delta: BAR,
                to_lane: Some(to),
            },
        },
        &notes,
        true,
    );
    carries_everything(
        true,
        |events, to| EditCommand::Event {
            edit: EventEdit::Move {
                events,
                delta: BAR,
                to_lane: Some(to),
            },
        },
        &notes,
        false,
    );
}

/// What the drag sent before the fix (an insert of the carried rows) drops
/// the region's notes: the case the fix closes.
#[test]
fn inserting_the_carried_rows_would_drop_the_regions_notes() {
    let (doc, seq, lane, other) = mixed(false);
    let s = Session::from_document(doc).unwrap();
    let ids = select_all(&s, seq, lane);
    let rows: Vec<EventRow> = s
        .lane_events(seq.0, lane.0)
        .unwrap()
        .events
        .into_iter()
        .filter(|r| ids.contains(&r.id))
        .collect();
    s.edit(
        EditCommand::Event {
            edit: EventEdit::Insert {
                seq: seq.0,
                lane: other.0,
                events: rows,
            },
        },
        None,
    )
    .unwrap();
    let (notes, _, regions) = summary(&s, seq, other);
    assert!(regions >= 1 && notes.is_empty(), "{notes:?}");
}

// MARK: Drawing makes regions (slice midi-regions Task 13). The editors
// insert through `EventEdit::Insert`; these pin the drawing rule end to
// end through a real session.

/// An empty song with one MIDI track: (session, seq, lane).
fn drawing_song() -> (std::sync::Arc<Session>, u64, u64) {
    let s = Session::new_empty().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    s.new_track(seq, vizdaw_ffi::tracks::TrackKindRow::Midi, None)
        .unwrap();
    let lane = s.lanes(seq).unwrap()[0].id;
    (s, seq, lane)
}

fn draw(s: &Session, seq: u64, lane: u64, tick: i64) -> Result<(), VizError> {
    let n = EventRow {
        pitch: 60,
        velocity: 0x8000,
        duration: Q,
        ..EventRow::blank(0, tick, EventKindRow::Note)
    };
    s.edit(
        EditCommand::Event {
            edit: EventEdit::Insert {
                seq,
                lane,
                events: vec![n],
            },
        },
        None,
    )
    .map(|_| ())
}

fn regions_of(s: &Session, seq: u64, lane: u64) -> Vec<(i64, i64, u64)> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .iter()
        .filter(|e| e.kind == EventKindRow::MidiRegion)
        .map(|e| (e.tick, e.duration, e.id))
        .collect()
}

#[test]
fn a_note_drawn_in_the_piano_roll_lands_in_the_region_under_it() {
    let (s, seq, lane) = drawing_song();
    s.edit(
        EditCommand::Region {
            edit: RegionEdit::Insert {
                seq,
                lane,
                tick: BAR,
                length: 2 * BAR,
                name: None,
                events: vec![],
            },
        },
        None,
    )
    .unwrap();
    let region = regions_of(&s, seq, lane)[0].2;
    draw(&s, seq, lane, BAR + Q).unwrap();
    let rows = s.lane_events(seq, lane).unwrap().events;
    let note = rows.iter().find(|e| e.kind == EventKindRow::Note).unwrap();
    assert_eq!(note.region, Some(region));
    assert_eq!(regions_of(&s, seq, lane).len(), 1, "no second region");
    s.undo().unwrap();
    assert!(
        s.lane_events(seq, lane)
            .unwrap()
            .events
            .iter()
            .all(|e| e.kind != EventKindRow::Note)
    );
}

#[test]
fn a_note_drawn_in_empty_space_gets_a_bar_region() {
    let (s, seq, lane) = drawing_song();
    draw(&s, seq, lane, 2 * BAR + Q).unwrap();
    let regions = regions_of(&s, seq, lane);
    assert_eq!(regions.len(), 1);
    assert_eq!((regions[0].0, regions[0].1), (2 * BAR, BAR));
    let rows = s.lane_events(seq, lane).unwrap().events;
    let note = rows.iter().find(|e| e.kind == EventKindRow::Note).unwrap();
    assert_eq!(note.region, Some(regions[0].2));
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Insert Events"),
        "one undo step"
    );
    s.undo().unwrap();
    assert!(regions_of(&s, seq, lane).is_empty(), "the region goes too");
}

/// A track's row counts its regions apart from its events, and a track
/// holding only an empty region is not blank: audio does not go under it.
#[test]
fn an_empty_region_is_no_event_but_its_track_is_not_blank() {
    let mut b = Builder::new();
    let (seq, lane) = b.sequence("S", "Keys", None).unwrap();
    let blank = Session::from_document(b.doc().clone()).unwrap();
    let audio = [EventKindRow::AudioRegion];
    let row = |s: &Session| s.lanes(seq.0).unwrap().remove(0);
    assert_eq!(vizdaw_ffi::tracks::row_refusal(&row(&blank), audio), None);

    region(&mut b, seq, lane, 0, BAR, None, vec![]);
    let s = Session::from_document(b.finish()).unwrap();
    let r = row(&s);
    assert_eq!((r.midi_event_count, r.midi_region_count), (0, 1));
    assert_eq!(r.region_count, 0);
    assert!(vizdaw_ffi::tracks::row_refusal(&r, audio).is_some());
}

// --- What a trim cut stays cut (owner, 2026-12-30), through a drag and a
// saved song. ---

/// A drag as the app sends it: each step replaces the one before, so an
/// edge pulled out and back in loses nothing, and only where it ends counts.
/// The end result is saved and read back.
#[test]
fn an_edge_drag_out_and_in_loses_nothing_and_one_out_brings_nothing_back() {
    let (s, seq, lane) = drawing_song();
    let row = |tick: i64, duration: i64| EventRow {
        pitch: 60,
        velocity: 0x8000,
        duration,
        ..EventRow::blank(0, tick, EventKindRow::Note)
    };
    let insert = RegionEdit::Insert {
        seq,
        lane,
        tick: 0,
        length: 2 * BAR,
        name: None,
        events: vec![row(2 * Q, 4 * Q), row(BAR + 2 * Q, Q)],
    };
    s.edit(EditCommand::Region { edit: insert }, None).unwrap();
    let region = regions_of(&s, seq, lane)[0].2;
    let trim = |length: i64| EditCommand::Region {
        edit: RegionEdit::Trim {
            region,
            start: 0,
            length,
        },
    };
    let rows = |s: &Session| s.lane_events(seq, lane).unwrap().events;
    let notes = |s: &Session| -> Vec<(i64, i64)> {
        rows(s)
            .iter()
            .filter(|e| e.kind == EventKindRow::Note)
            .map(|e| (e.tick, e.duration))
            .collect()
    };
    s.edit(trim(BAR), None).unwrap();
    let before = rows(&s);
    let drag = |steps: &[i64]| {
        s.begin_edit("Trim Region".into()).unwrap();
        for length in steps {
            s.edit_gesture(trim(*length), None).unwrap();
        }
        s.end_edit().unwrap();
    };
    drag(&[3 * BAR, 2 * BAR, 3 * Q]);
    // The cut note is as long as it is heard, the hidden one still there.
    let kept = vec![(2 * Q, Q), (BAR + 2 * Q, Q)];
    assert_eq!(notes(&s), kept, "out and back in");
    s.undo().unwrap();
    drag(&[2 * Q, 4 * BAR, 2 * BAR]);
    assert_eq!(notes(&s), vec![(2 * Q, 2 * Q)], "in and out");
    assert_eq!(regions_of(&s, seq, lane), vec![(0, 2 * BAR, region)]);
    let grown = rows(&s);
    s.undo().unwrap();
    assert_eq!(rows(&s), before, "one Undo");
    s.redo().unwrap();
    assert_eq!(rows(&s), grown);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Trim.vizdaw").display().to_string();
    s.save_as(path.clone()).unwrap();
    drop(s);
    assert_eq!(rows(&Session::open(path).unwrap()), grown);
}
