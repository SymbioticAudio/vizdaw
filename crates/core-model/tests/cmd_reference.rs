use core_model::ModelError;
use core_model::command::{
    AudioCmd, Command, Context, DrumCmd, EventCmd, LaneCmd, MediaCmd, ReferenceCmd, RegionCmd,
    RoutingCmd, SequenceCmd, apply, apply_in,
};
use core_model::document::{DestKind, Destination, Document, DocumentRepr, Settings};
use core_model::event::{EventBody, EventKind, EventSpec, Fade, LoopCount};
use core_model::ids::{
    AnyId, Counters, DestId, EventId, LaneId, MediaId, OutputPathId, PluginInstanceId, SeqId,
};
use core_model::lane::QuantizeSpec;
use core_model::mixer::{PluginRef, PluginSlot};
use core_model::query::{flatten, seq_length, use_count, users_of};
use core_model::rules::{find_cycle, validate};
use core_model::selection::{Selection, ViewFilter};
use core_model::sequence::SeqLength;
use core_model::time::{PPQ, Tick};

const Q: i64 = PPQ;

fn run(d: &Document, c: Command) -> core_model::Result<Document> {
    apply(d, &c).map(|a| a.doc)
}

fn rc(c: ReferenceCmd) -> Command {
    Command::Reference(c)
}

fn insert(d: &Document, seq: u64, lane: u64, specs: Vec<EventSpec>) -> Document {
    run(
        d,
        Command::Event(EventCmd::Insert {
            seq: SeqId(seq),
            lane: LaneId(lane),
            events: specs,
        }),
    )
    .unwrap()
}

fn note(beat: i64, pitch: u8) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::note(pitch, 100, Tick(Q)))
}

fn insert_ref(
    d: &Document,
    seq: u64,
    lane: u64,
    beat: i64,
    target: u64,
) -> core_model::Result<Document> {
    run(
        d,
        rc(ReferenceCmd::Insert {
            seq: SeqId(seq),
            lane: LaneId(lane),
            tick: Tick(beat * Q),
            target: SeqId(target),
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 0,
        }),
    )
}

/// dest0, dest1 (plugins). Sequences 0..3, each with one lane (lane i);
/// lane0 -> dest0, lane1 -> dest1. seq1 has notes 60 @0 and 62 @1.
fn base() -> Document {
    let dest = |i: u64| Destination {
        id: DestId(i),
        name: format!("D{i}"),
        kind: DestKind::PluginInstrument {
            slot: PluginSlot::new(PluginInstanceId(i), PluginRef::from_legacy("p")),
        },
        default_patch: None,
        return_latency_ms: 0.0,
        midi_mix: Default::default(),
        mpe: None,
    };
    let mut d = Document::from_parts(DocumentRepr {
        settings: Settings::default(),
        instruments: vec![dest(0), dest(1)],
        outputs: vec![],
        media: vec![],
        sequences: vec![],
        mixer: None,
        counters: Counters {
            dest: 2,
            plugin: 2,
            ..Counters::default()
        },
    })
    .unwrap();
    for name in ["Song", "Verse", "Fill"] {
        d = run(
            &d,
            Command::Sequence(SequenceCmd::New { name: name.into() }),
        )
        .unwrap();
    }
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetDest {
            seq: SeqId(0),
            lane: LaneId(0),
            dest: Some(DestId(0)),
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetDest {
            seq: SeqId(1),
            lane: LaneId(1),
            dest: Some(DestId(1)),
        }),
    )
    .unwrap();
    insert(&d, 1, 1, vec![note(0, 60), note(1, 62)])
}

/// Comparable view of a flattened sequence: (tick, dest, group/channel, body).
fn played(d: &Document, seq: u64) -> Vec<String> {
    let mut v: Vec<String> = flatten(d, SeqId(seq), None, &ViewFilter::default())
        .unwrap()
        .map(|r| {
            format!(
                "{:?}|{:?}|{:?}|{:?}",
                r.tick, r.dest, r.group_channel, r.body
            )
        })
        .collect();
    v.sort();
    v
}

// Review focus #1: re-pointing must not be able to create a cycle.
#[test]
fn re_point_refuses_cycles() {
    // seq3 "x" is a harmless target.
    let d = run(
        &base(),
        Command::Sequence(SequenceCmd::New { name: "x".into() }),
    )
    .unwrap();
    let d = insert_ref(&d, 0, 0, 0, 1).unwrap(); // ev3: song -> verse
    let d = insert_ref(&d, 1, 1, 4, 2).unwrap(); // ev4: verse -> fill
    let d = insert_ref(&d, 2, 2, 0, 3).unwrap(); // ev5: fill -> x
    assert_eq!(find_cycle(&d), None);
    // fill -> song would close song -> verse -> fill -> song.
    let err = run(
        &d,
        rc(ReferenceCmd::RePoint {
            event: EventId(5),
            target: SeqId(0),
        }),
    )
    .unwrap_err();
    assert_eq!(
        err,
        ModelError::Cycle {
            path: vec![SeqId(2), SeqId(0), SeqId(1), SeqId(2)]
        }
    );
    // fill -> fill is a self-cycle.
    let err = run(
        &d,
        rc(ReferenceCmd::RePoint {
            event: EventId(5),
            target: SeqId(2),
        }),
    )
    .unwrap_err();
    assert_eq!(
        err,
        ModelError::Cycle {
            path: vec![SeqId(2), SeqId(2)]
        }
    );
    // Inserting fill -> verse directly is refused the same way.
    assert!(matches!(
        insert_ref(&d, 2, 2, 0, 1),
        Err(ModelError::Cycle { .. })
    ));
    // A harmless re-point succeeds; re-pointing a note is invalid.
    let ok = run(
        &d,
        rc(ReferenceCmd::RePoint {
            event: EventId(3),
            target: SeqId(3),
        }),
    )
    .unwrap();
    assert_eq!(users_of(&ok, SeqId(3)), vec![EventId(3), EventId(5)]);
    assert!(matches!(
        run(
            &d,
            rc(ReferenceCmd::RePoint {
                event: EventId(0),
                target: SeqId(3)
            })
        ),
        Err(ModelError::Invalid { .. })
    ));
}

#[test]
fn private_copy_versus_flatten() {
    let d = insert_ref(&base(), 0, 0, 4, 1).unwrap(); // ev3 (ev2 is Verse's MIDI region)
    let before = played(&d, 0);

    let a = apply(&d, &rc(ReferenceCmd::MakePrivateCopy { event: EventId(3) })).unwrap();
    // The copy and its lanes are reported.
    let copy_lane = a.doc.sequence(SeqId(3)).unwrap().lanes[0].id;
    assert_eq!(
        a.report.created,
        vec![AnyId::Seq(SeqId(3)), AnyId::Lane(copy_lane)]
    );
    assert_eq!(a.doc.sequence(SeqId(3)).unwrap().name, "Verse (copy)");
    assert_eq!(use_count(&a.doc, SeqId(1)), 0);
    assert_eq!(users_of(&a.doc, SeqId(3)), vec![EventId(3)]);
    assert_eq!(played(&a.doc, 0), before);
    assert!(validate(&a.doc).is_empty());

    let f = apply(&d, &rc(ReferenceCmd::Flatten { event: EventId(3) })).unwrap();
    assert_eq!(use_count(&f.doc, SeqId(1)), 0);
    assert!(f.doc.event(EventId(3)).is_err());
    assert_eq!(f.report.removed, vec![AnyId::Event(EventId(3))]);
    assert_eq!(played(&f.doc, 0), before);
    // Inlined notes carry the inner lane's destination explicitly.
    let (e, loc) = f.doc.event(EventId(4)).unwrap();
    assert_eq!(
        (e.tick, e.dest, loc.lane),
        (Tick(4 * Q), Some(DestId(1)), LaneId(0))
    );
    assert!(validate(&f.doc).is_empty());
}

#[test]
fn flatten_applies_length_loop_and_transpose() {
    let d = run(
        &base(),
        rc(ReferenceCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            target: SeqId(1),
            length: Some(Tick(Q)),
            loop_count: LoopCount::Count(3),
            transpose: 2,
        }),
    )
    .unwrap();
    let before = played(&d, 0);
    let f = run(&d, rc(ReferenceCmd::Flatten { event: EventId(3) })).unwrap();
    assert_eq!(played(&f, 0), before);
    let pitches: Vec<(Tick, EventBody)> = f
        .lane(SeqId(0), LaneId(0))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        // The notes; the region over them is `flatten_makes_one_region`'s.
        .filter(|e| !matches!(e.body, EventBody::MidiRegion { .. }))
        .map(|e| (e.tick, e.body.clone()))
        .collect();
    assert_eq!(
        pitches,
        vec![
            (Tick(0), EventBody::note(62, 100, Tick(Q))),
            (Tick(Q), EventBody::note(62, 100, Tick(Q))),
            (Tick(2 * Q), EventBody::note(62, 100, Tick(Q))),
        ]
    );
}

#[test]
fn flatten_does_not_transpose_drum_lane_notes() {
    // Verse's lane1 becomes a drum lane; a transposed use inlines its notes
    // at their original pitches (ruling O21).
    let d = run(
        &base(),
        Command::Drum(DrumCmd::MarkDrumLane {
            seq: SeqId(1),
            lane: LaneId(1),
            drum: true,
        }),
    )
    .unwrap();
    let d = run(
        &d,
        rc(ReferenceCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            target: SeqId(1),
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 5,
        }),
    )
    .unwrap();
    let before = played(&d, 0);
    let reference = d
        .lane(SeqId(0), LaneId(0))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .find(|e| matches!(e.body, EventBody::Reference { .. }))
        .unwrap()
        .id;
    let f = run(&d, rc(ReferenceCmd::Flatten { event: reference })).unwrap();
    assert_eq!(played(&f, 0), before);
    let pitches: Vec<u8> = f
        .lane(SeqId(0), LaneId(0))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some(pitch),
            _ => None,
        })
        .collect();
    assert_eq!(pitches, vec![60, 62]);
}

#[test]
fn set_params_validates() {
    let d = insert_ref(&base(), 0, 0, 0, 1).unwrap();
    let d2 = run(
        &d,
        rc(ReferenceCmd::SetParams {
            event: EventId(3),
            length: Some(Tick(Q * 8)),
            loop_count: LoopCount::Fill,
            transpose: -5,
        }),
    )
    .unwrap();
    assert_eq!(seq_length(&d2, SeqId(0)).unwrap(), Tick(Q * 8));
    assert!(
        run(
            &d,
            rc(ReferenceCmd::SetParams {
                event: EventId(3),
                length: None,
                loop_count: LoopCount::Count(0),
                transpose: 0
            })
        )
        .is_err()
    );
    assert!(matches!(
        run(
            &d,
            rc(ReferenceCmd::SetParams {
                event: EventId(0),
                length: None,
                loop_count: LoopCount::Count(1),
                transpose: 0
            })
        ),
        Err(ModelError::Invalid { .. })
    ));
}

fn selection(range: (i64, i64), lanes: &[(u64, u64)]) -> Selection {
    Selection {
        time_range: Some((Tick(range.0), Tick(range.1))),
        lanes: lanes.iter().map(|(s, l)| (SeqId(*s), LaneId(*l))).collect(),
        events: Default::default(),
    }
}

/// Song with two lanes (lane0, lane3) holding notes at beats 1, 5 and 9.
fn two_lane_song() -> Document {
    let d = run(
        &base(),
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "B".into(),
            index: None,
        }),
    )
    .unwrap();
    let d = insert(&d, 0, 0, vec![note(1, 40), note(5, 41), note(9, 42)]);
    insert(&d, 0, 3, vec![note(1, 50), note(5, 51), note(9, 52)])
}

#[test]
fn make_reference_from_selection_multi_lane_rounded() {
    let d = two_lane_song();
    let before = played(&d, 0);
    let sel = selection((5 * Q, 6 * Q), &[(0, 0), (0, 3)]);
    let filter = ViewFilter::default();
    let a = apply_in(
        &d,
        Context {
            selection: &sel,
            filter: &filter,
        },
        &rc(ReferenceCmd::FromSelection {
            seq: SeqId(0),
            per_lane: false,
            round_to_bars: true,
            loop_count: LoopCount::Count(1),
        }),
    )
    .unwrap();
    let new = a.doc.sequence(SeqId(3)).unwrap();
    assert_eq!(new.lanes.len(), 2);
    assert_eq!(new.length, SeqLength::Locked(Tick(4 * Q)));
    assert_eq!(new.lanes[0].midi_dest, Some(DestId(0)));
    // The moved notes keep their ids and sit at beat 1 of the new sequence.
    let (e, loc) = a.doc.event(EventId(4)).unwrap();
    assert_eq!((e.tick, loc.seq), (Tick(Q), SeqId(3)));
    assert_eq!(users_of(&a.doc, SeqId(3)).len(), 1);
    assert_eq!(played(&a.doc, 0), before);
    assert!(validate(&a.doc).is_empty(), "{:?}", validate(&a.doc));
}

#[test]
fn make_reference_from_selection_per_lane_with_loop() {
    let d = two_lane_song();
    let sel = selection((4 * Q, 8 * Q), &[(0, 0), (0, 3)]);
    let filter = ViewFilter::default();
    let a = apply_in(
        &d,
        Context {
            selection: &sel,
            filter: &filter,
        },
        &rc(ReferenceCmd::FromSelection {
            seq: SeqId(0),
            per_lane: true,
            round_to_bars: false,
            loop_count: LoopCount::Count(2),
        }),
    )
    .unwrap();
    assert_eq!(a.doc.sequences().len(), 5);
    assert_eq!(users_of(&a.doc, SeqId(3)).len(), 1);
    assert_eq!(users_of(&a.doc, SeqId(4)).len(), 1);
    let refs = users_of(&a.doc, SeqId(4));
    let (r, loc) = a.doc.event(refs[0]).unwrap();
    assert_eq!(loc.lane, LaneId(3));
    assert!(matches!(
        r.body,
        EventBody::Reference {
            loop_count: LoopCount::Count(2),
            ..
        }
    ));
}

#[test]
fn make_reference_from_selection_needs_range_and_lanes() {
    let d = two_lane_song();
    let filter = ViewFilter::default();
    let cmd = rc(ReferenceCmd::FromSelection {
        seq: SeqId(0),
        per_lane: false,
        round_to_bars: false,
        loop_count: LoopCount::Count(1),
    });
    let empty = Selection::default();
    assert!(
        apply_in(
            &d,
            Context {
                selection: &empty,
                filter: &filter
            },
            &cmd
        )
        .is_err()
    );
    let no_lanes = selection((0, Q), &[]);
    assert!(
        apply_in(
            &d,
            Context {
                selection: &no_lanes,
                filter: &filter
            },
            &cmd
        )
        .is_err()
    );
}

/// Gap slice Task 14: Make Reference over named tracks and a named range
/// is Make Reference from the selection over the same notes, and it
/// neither reads nor changes the document's selection.
#[test]
fn from_range_equals_from_selection_over_the_same_notes() {
    let d = two_lane_song();
    let filter = ViewFilter::default();
    let sel = selection((4 * Q, 8 * Q), &[(0, 0), (0, 3)]);
    let by_selection = apply_in(
        &d,
        Context {
            selection: &sel,
            filter: &filter,
        },
        &rc(ReferenceCmd::FromSelection {
            seq: SeqId(0),
            per_lane: true,
            round_to_bars: false,
            loop_count: LoopCount::Count(2),
        }),
    )
    .unwrap();
    let range_cmd = rc(ReferenceCmd::FromRange {
        seq: SeqId(0),
        lanes: vec![LaneId(3), LaneId(0)],
        range: (Tick(4 * Q), Tick(8 * Q)),
        per_lane: true,
        round_to_bars: false,
        loop_count: LoopCount::Count(2),
    });
    // An empty selection: the range form must not need it.
    let by_range = apply_in(
        &d,
        Context {
            selection: &Selection::default(),
            filter: &filter,
        },
        &range_cmd,
    )
    .unwrap();
    assert_eq!(by_range.doc, by_selection.doc);
    assert_eq!(by_range.report.moved, by_selection.report.moved);
    // The two notes and the MIDI region each sits in (ev7 and ev13 fill
    // the range's bar, so each moves whole, its id kept).
    let mut moved = by_range.report.moved.clone();
    moved.sort();
    assert_eq!(
        moved,
        [4, 7, 10, 13].map(|i| AnyId::Event(EventId(i))).to_vec()
    );
    // Each new track is a copy of its source (spec §12 C4).
    assert_eq!(
        by_range.report.copied,
        vec![
            (AnyId::Lane(LaneId(0)), AnyId::Lane(LaneId(4))),
            (AnyId::Lane(LaneId(3)), AnyId::Lane(LaneId(5))),
        ]
    );
    assert!(validate(&by_range.doc).is_empty());

    // The document's selection, elsewhere, stays exactly as it was.
    let mut h = core_model::history::History::new(d.clone());
    let elsewhere = selection((0, 2 * Q), &[(0, 3)]);
    h.set_selection(elsewhere.clone());
    h.execute(&range_cmd, &filter).unwrap();
    assert_eq!(h.selection(), &elsewhere);
    assert_eq!(h.doc(), &by_selection.doc);
}

/// A named track not in the sequence, an empty range or no tracks is
/// refused, and nothing changes.
#[test]
fn from_range_refuses_bad_tracks_and_ranges() {
    let d = two_lane_song();
    let cmd = |lanes: Vec<u64>, a: i64, b: i64| {
        rc(ReferenceCmd::FromRange {
            seq: SeqId(0),
            lanes: lanes.into_iter().map(LaneId).collect(),
            range: (Tick(a), Tick(b)),
            per_lane: false,
            round_to_bars: false,
            loop_count: LoopCount::Count(1),
        })
    };
    assert!(matches!(
        run(&d, cmd(vec![1], 0, Q)),
        Err(ModelError::Invalid { .. })
    ));
    assert!(run(&d, cmd(vec![0], Q, Q)).is_err());
    assert!(run(&d, cmd(vec![], 0, Q)).is_err());
}

#[test]
fn flattening_a_span_longer_than_its_events_keeps_the_length() {
    // Song references the empty "Fill" (one bar) twice: two bars long.
    let d = run(
        &base(),
        rc(ReferenceCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            target: SeqId(2),
            length: None,
            loop_count: LoopCount::Count(2),
            transpose: 0,
        }),
    )
    .unwrap();
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(8 * Q));
    let a = apply(&d, &rc(ReferenceCmd::Flatten { event: EventId(3) })).unwrap();
    assert_eq!(
        a.doc.sequence(SeqId(0)).unwrap().length,
        SeqLength::Locked(Tick(8 * Q))
    );
    assert_eq!(a.report.warnings.len(), 1);
}

#[test]
fn flattening_unresolved_events_warns() {
    // Verse's lane has a destination; Fill's does not.
    let d = insert(&base(), 2, 2, vec![note(0, 70)]);
    let d = insert_ref(&d, 0, 0, 0, 2).unwrap();
    let a = apply(&d, &rc(ReferenceCmd::Flatten { event: EventId(5) })).unwrap();
    assert!(
        a.report
            .warnings
            .iter()
            .any(|w| w.contains("no destination"))
    );
}

fn flags(d: &Document, seq: u64, lane: u64, mute: Option<bool>, solo: Option<bool>) -> Document {
    run(
        d,
        Command::Lane(LaneCmd::SetFlags {
            seq: SeqId(seq),
            lane: LaneId(lane),
            mute,
            solo,
            arm: None,
        }),
    )
    .unwrap()
}

fn lane_events(d: &Document, seq: u64, lane: u64) -> Vec<(Tick, bool, EventBody)> {
    d.lane(SeqId(seq), LaneId(lane))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .map(|e| (e.tick, e.mute, e.body.clone()))
        .collect()
}

#[test]
fn flattening_a_muted_reference_inlines_muted_events() {
    let mut r = EventSpec::new(Tick(0), EventBody::reference(SeqId(1)));
    r.mute = true;
    let d = insert(&base(), 0, 0, vec![r]); // ev3
    let before = played(&d, 0);
    assert!(before.is_empty());
    let f = run(&d, rc(ReferenceCmd::Flatten { event: EventId(3) })).unwrap();
    assert_eq!(played(&f, 0), before);
    // The notes are muted; the region over them is not.
    let mut ev = lane_events(&f, 0, 0);
    ev.retain(|(_, _, b)| !matches!(b, EventBody::MidiRegion { .. }));
    assert_eq!(ev.len(), 2);
    assert!(ev.iter().all(|(_, mute, _)| *mute));
}

#[test]
fn flattening_a_two_level_nested_reference() {
    // Fill (dest0, note 70 @0) <- Verse at beat 2 <- Song at beat 4.
    let d = run(
        &base(),
        Command::Lane(LaneCmd::SetDest {
            seq: SeqId(2),
            lane: LaneId(2),
            dest: Some(DestId(0)),
        }),
    )
    .unwrap();
    let d = insert(&d, 2, 2, vec![note(0, 70)]); // ev3, its region ev4
    let d = insert_ref(&d, 1, 1, 2, 2).unwrap(); // ev5
    let d = insert_ref(&d, 0, 0, 4, 1).unwrap(); // ev6
    let before = played(&d, 0);
    let f = run(&d, rc(ReferenceCmd::Flatten { event: EventId(6) })).unwrap();
    assert_eq!(played(&f, 0), before);
    let ev: Vec<(Tick, u8)> = lane_events(&f, 0, 0)
        .into_iter()
        .filter_map(|(t, _, b)| match b {
            EventBody::Note { pitch, .. } => Some((t, pitch)),
            _ => None,
        })
        .collect();
    assert_eq!(
        ev,
        vec![(Tick(4 * Q), 60), (Tick(5 * Q), 62), (Tick(6 * Q), 70)]
    );
    assert_eq!(use_count(&f, SeqId(1)), 0);
    assert_eq!(use_count(&f, SeqId(2)), 1); // only Verse's own use remains
    assert!(validate(&f).is_empty());
}

#[test]
fn flatten_warns_about_lost_audio_output_and_owner_quantize() {
    let mut d = base();
    d = run(
        &d,
        Command::Routing(RoutingCmd::AddOutput {
            name: "Main".into(),
            reference: "bus:0".into(),
        }),
    )
    .unwrap();
    d = run(
        &d,
        Command::Media(MediaCmd::Add {
            path: "Media/a.wav".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 48_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetOutput {
            seq: SeqId(1),
            lane: LaneId(1),
            output: Some(OutputPathId(0)),
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Audio(AudioCmd::Insert {
            seq: SeqId(1),
            lane: LaneId(1),
            tick: Tick(0),
            media: MediaId(0),
            source_offset: 0,
            length: 24_000,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetPlayQuantize {
            seq: SeqId(0),
            lane: LaneId(0),
            quantize: Some(QuantizeSpec::grid(Tick(Q), 100)),
        }),
    )
    .unwrap();
    let d = insert_ref(&d, 0, 0, 0, 1).unwrap();
    let r = users_of(&d, SeqId(1))[0];
    let a = apply(&d, &rc(ReferenceCmd::Flatten { event: r })).unwrap();
    let w = a.report.warnings.join("\n");
    assert!(w.contains("audio output"), "{w}");
    assert!(w.contains("play quantize"), "{w}");
}

#[test]
fn make_reference_from_selection_keeps_lane_properties() {
    // lane0 muted, lane3 shifted by half a beat and a drum lane; a CC on
    // lane3 is hidden by the view and must stay behind.
    let d = two_lane_song();
    let d = flags(&d, 0, 0, Some(true), None);
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetPlayShift {
            seq: SeqId(0),
            lane: LaneId(3),
            shift: Tick(Q / 2),
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Drum(core_model::command::DrumCmd::MarkDrumLane {
            seq: SeqId(0),
            lane: LaneId(3),
            drum: true,
        }),
    )
    .unwrap();
    let cc = EventSpec::new(Tick(5 * Q), EventBody::Cc { index: 1, value: 9 });
    let d = insert(&d, 0, 3, vec![cc]);
    let cc_id = EventId(15);
    assert!(matches!(
        d.event(cc_id).unwrap().0.body,
        EventBody::Cc { .. }
    ));
    let before = played(&d, 0);
    let sel = selection((4 * Q, 8 * Q), &[(0, 0), (0, 3)]);
    let mut filter = ViewFilter::default();
    filter.hidden_kinds.insert(EventKind::Cc);
    let a = apply_in(
        &d,
        Context {
            selection: &sel,
            filter: &filter,
        },
        &rc(ReferenceCmd::FromSelection {
            seq: SeqId(0),
            per_lane: false,
            round_to_bars: false,
            loop_count: LoopCount::Count(1),
        }),
    )
    .unwrap();
    assert_eq!(played(&a.doc, 0), before);
    let new = a.doc.sequence(SeqId(3)).unwrap();
    assert!(new.lanes[0].mute);
    assert!(!new.lanes[1].mute);
    assert_eq!(new.lanes[1].play_shift, Tick(Q / 2));
    assert!(new.lanes[1].drum.is_some());
    // The hidden CC stayed on the original lane.
    assert_eq!(a.doc.event(cc_id).unwrap().1.lane, LaneId(3));
    // The report lists the new lanes and takes and the moved events.
    for l in &new.lanes {
        assert!(a.report.created.contains(&AnyId::Lane(l.id)));
        assert!(a.report.created.contains(&AnyId::Take(l.active_take)));
    }
    // Notes at beat 5: ev4 on lane0, ev10 on lane3 (each take's notes
    // are followed by their MIDI regions).
    assert!(a.report.moved.contains(&AnyId::Event(EventId(4))));
    assert!(a.report.moved.contains(&AnyId::Event(EventId(10))));
    assert!(!a.report.moved.contains(&AnyId::Event(cc_id)));
    assert!(validate(&a.doc).is_empty(), "{:?}", validate(&a.doc));
}

fn out_of_range(r: core_model::Result<Document>, want: &str) {
    match r {
        Err(ModelError::OutOfRange { field, .. }) => assert_eq!(field, want),
        other => panic!("wanted {want} out of range, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn edit_commands_refuse_ticks_beyond_the_limit_and_leave_the_model_unchanged() {
    use core_model::rules::MAX_TICKS;
    let d = base();
    let before = core_model::file::to_json(&d).unwrap();
    let far = Tick(MAX_TICKS + 1);
    out_of_range(
        run(
            &d,
            Command::Sequence(SequenceCmd::SetStartOffset {
                seq: SeqId(0),
                offset: far,
            }),
        ),
        "start_offset",
    );
    out_of_range(
        run(
            &d,
            Command::Sequence(SequenceCmd::SetLength {
                seq: SeqId(0),
                length: SeqLength::Locked(far),
            }),
        ),
        "length",
    );
    out_of_range(
        run(
            &d,
            Command::Lane(LaneCmd::SetLength {
                seq: SeqId(0),
                lane: LaneId(0),
                length: Some(far),
                looped: false,
                locked: false,
            }),
        ),
        "lane.length",
    );
    // A selection spanning more than 2^40 (and one starting beyond it).
    let filter = ViewFilter::default();
    for range in [(-MAX_TICKS, MAX_TICKS), (MAX_TICKS + 1, MAX_TICKS + 2)] {
        let sel = selection(range, &[(0, 0)]);
        let r = apply_in(
            &d,
            Context {
                selection: &sel,
                filter: &filter,
            },
            &rc(ReferenceCmd::FromSelection {
                seq: SeqId(0),
                per_lane: false,
                round_to_bars: false,
                loop_count: LoopCount::Count(1),
            }),
        )
        .map(|a| a.doc);
        match r {
            Err(ModelError::OutOfRange { field, .. }) => {
                assert!(
                    field == "length" || field == "selection.time_range",
                    "{field}"
                )
            }
            other => panic!("accepted {range:?}: {:?}", other.map(|_| ())),
        }
    }
    assert_eq!(core_model::file::to_json(&d).unwrap(), before);
}

#[test]
fn a_project_at_the_limit_saves_and_reopens() {
    use core_model::rules::MAX_TICKS;
    let d = base();
    let d = run(
        &d,
        Command::Sequence(SequenceCmd::SetStartOffset {
            seq: SeqId(0),
            offset: Tick(MAX_TICKS),
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Sequence(SequenceCmd::SetLength {
            seq: SeqId(0),
            length: SeqLength::Locked(Tick(MAX_TICKS)),
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetLength {
            seq: SeqId(0),
            lane: LaneId(0),
            length: Some(Tick(MAX_TICKS)),
            looped: false,
            locked: false,
        }),
    )
    .unwrap();
    let text = core_model::file::to_json(&d).unwrap();
    let back = core_model::file::from_json(&text).expect("reopens");
    assert_eq!(core_model::file::to_json(&back).unwrap(), text);
}

/// A region the reference window cuts short keeps fades that fit it: like
/// a trim, the fade in first, then the fade out (5a Ruling 1). Before,
/// Flatten stored the clipped length with the old fades and was refused
/// ("region.fades" out of range; found by the property tests).
#[test]
fn flatten_fits_the_fades_of_a_region_the_window_clips() {
    let mut d = Document::new();
    for name in ["Song", "Clip"] {
        d = run(
            &d,
            Command::Sequence(SequenceCmd::New { name: name.into() }),
        )
        .unwrap();
    }
    d = run(
        &d,
        Command::Media(MediaCmd::Add {
            path: "Media/m.caf".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 480_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    )
    .unwrap();
    // One second (two beats at 120 BPM), fades 30 000 + 10 000 frames.
    let fade = |n| Fade {
        length_frames: n,
        ..Fade::default()
    };
    d = run(
        &d,
        Command::Audio(AudioCmd::Insert {
            seq: SeqId(1),
            lane: LaneId(1),
            tick: Tick(0),
            media: MediaId(0),
            source_offset: 0,
            length: 48_000,
            gain_db: 0.0,
            fade_in: fade(30_000),
            fade_out: fade(10_000),
        }),
    )
    .unwrap();
    // A one-beat use: the region plays 24 000 frames.
    d = run(
        &d,
        rc(ReferenceCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            target: SeqId(1),
            length: Some(Tick(Q)),
            loop_count: LoopCount::Count(1),
            transpose: 0,
        }),
    )
    .unwrap();
    let r = EventId(1);
    let before = played(&d, 0);
    for cmd in [
        ReferenceCmd::MakePrivateCopy { event: r },
        ReferenceCmd::Flatten { event: r },
    ] {
        let a = apply(&d, &rc(cmd.clone())).unwrap_or_else(|e| panic!("{cmd:?}: {e:?}"));
        assert_eq!(played(&a.doc, 0), before, "{cmd:?}");
        assert!(validate(&a.doc).is_empty(), "{:?}", validate(&a.doc));
    }
    let f = run(&d, rc(ReferenceCmd::Flatten { event: r })).unwrap();
    let region = f
        .all_events()
        .find_map(|(_, e)| match &e.body {
            EventBody::AudioRegion {
                length,
                fade_in,
                fade_out,
                ..
            } => Some((*length, fade_in.length_frames, fade_out.length_frames)),
            _ => None,
        })
        .unwrap();
    assert_eq!(region, (24_000, 24_000, 0));
}

// ------------------------------------------- MIDI regions (regions Task 23)

/// The MIDI regions on a track's active take: `(id, tick, length, name,
/// mute)`.
fn regions_on(d: &Document, seq: u64, lane: u64) -> Vec<(EventId, i64, i64, Option<String>, bool)> {
    let l = d.lane(SeqId(seq), LaneId(lane)).unwrap();
    l.active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match &e.body {
            EventBody::MidiRegion { length, name, .. } => {
                Some((e.id, e.tick.0, length.0, name.clone(), e.mute))
            }
            _ => None,
        })
        .collect()
}

/// The notes on a track's active take: `(tick, pitch, owner)`.
fn notes_on(d: &Document, seq: u64, lane: u64) -> Vec<(i64, u8, Option<EventId>)> {
    let l = d.lane(SeqId(seq), LaneId(lane)).unwrap();
    l.active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some((e.tick.0, pitch, e.region)),
            _ => None,
        })
        .collect()
}

/// [`two_lane_song`] with lane 0's bar-2 region trimmed to its first two
/// beats, so its note at beat 7 is hidden; gives the region's id.
fn song_with_a_trimmed_region() -> (Document, EventId) {
    let d = insert(&two_lane_song(), 0, 0, vec![note(7, 43)]);
    let region = regions_on(&d, 0, 0)
        .into_iter()
        .find(|r| r.1 == 4 * Q)
        .unwrap()
        .0;
    let d = run(
        &d,
        Command::Region(RegionCmd::Trim {
            region,
            start: Tick(4 * Q),
            length: Tick(2 * Q),
        }),
    )
    .unwrap();
    (d, region)
}

/// Make Reference from the selection with `region` selected over its
/// window.
fn reference_from_selected(d: &Document, region: EventId) -> core_model::command::Applied {
    let mut sel = selection((4 * Q, 6 * Q), &[(0, 0)]);
    sel.events.insert(region);
    apply_in(
        d,
        Context {
            selection: &sel,
            filter: &ViewFilter::default(),
        },
        &rc(ReferenceCmd::FromSelection {
            seq: SeqId(0),
            per_lane: false,
            round_to_bars: false,
            loop_count: LoopCount::Count(1),
        }),
    )
    .unwrap()
}

#[test]
fn make_reference_from_a_selected_region_moves_its_notes_into_a_region() {
    let (d, region) = song_with_a_trimmed_region();
    let a = reference_from_selected(&d, region);
    // The region moves whole: its id, its window from the new sequence's
    // start, and both its notes, the hidden one too.
    let name = Some("Track 1".to_owned());
    assert_eq!(
        regions_on(&a.doc, 3, 4),
        vec![(region, 0, 2 * Q, name, false)]
    );
    assert_eq!(
        notes_on(&a.doc, 3, 4),
        vec![(Q, 41, Some(region)), (3 * Q, 43, Some(region))]
    );
    // Nothing of it is left on the source track.
    assert!(regions_on(&a.doc, 0, 0).iter().all(|r| r.0 != region));
    assert!(notes_on(&a.doc, 0, 0).iter().all(|n| n.2 != Some(region)));
    assert!(validate(&a.doc).is_empty(), "{:?}", validate(&a.doc));
}

/// A long region over bars 1 to 3 of lane 0 owning its three notes, named
/// "Long"; and lane 3's own notes.
fn song_with_a_long_region() -> Document {
    let d = run(
        &base(),
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "B".into(),
            index: None,
        }),
    )
    .unwrap();
    let d = run(
        &d,
        Command::Region(RegionCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            length: Tick(12 * Q),
            name: Some("Long".into()),
            events: vec![note(1, 40), note(5, 41), note(9, 42)],
        }),
    )
    .unwrap();
    insert(&d, 0, 3, vec![note(1, 50), note(5, 51), note(9, 52)])
}

fn reference_from_bar_two(d: &Document) -> core_model::command::Applied {
    apply(
        d,
        &rc(ReferenceCmd::FromRange {
            seq: SeqId(0),
            lanes: vec![LaneId(0), LaneId(3)],
            range: (Tick(4 * Q), Tick(8 * Q)),
            per_lane: false,
            round_to_bars: false,
            loop_count: LoopCount::Count(1),
        }),
    )
    .unwrap()
}

#[test]
fn make_reference_from_range_wraps_the_moved_events() {
    let d = song_with_a_long_region();
    let long = regions_on(&d, 0, 0)[0].0;
    let a = reference_from_bar_two(&d);
    // The long region stays, with the notes outside the range.
    assert_eq!(
        regions_on(&a.doc, 0, 0),
        vec![(long, 0, 12 * Q, Some("Long".into()), false)]
    );
    assert_eq!(
        notes_on(&a.doc, 0, 0),
        vec![(Q, 40, Some(long)), (9 * Q, 42, Some(long))]
    );
    // The moved note is in a region that mirrors its window, clipped to
    // the range.
    let new = regions_on(&a.doc, 3, 4);
    let [(id, 0, len, name, false)] = &new[..] else {
        panic!("{new:?}");
    };
    assert_eq!((*len, name.as_deref()), (4 * Q, Some("Long")));
    assert_eq!(notes_on(&a.doc, 3, 4), vec![(Q, 41, Some(*id))]);
    // Lane 3's bar-2 region moves whole, with its note.
    let b = regions_on(&a.doc, 3, 5);
    assert_eq!(b.len(), 1);
    assert_eq!(notes_on(&a.doc, 3, 5), vec![(Q, 51, Some(b[0].0))]);
    assert!(regions_on(&a.doc, 0, 3).iter().all(|r| r.1 != 4 * Q));
    assert!(validate(&a.doc).is_empty(), "{:?}", validate(&a.doc));
}

fn flattened() -> (Document, core_model::command::Applied) {
    let d = insert_ref(&base(), 0, 0, 4, 1).unwrap();
    let f = apply(&d, &rc(ReferenceCmd::Flatten { event: EventId(3) })).unwrap();
    (d, f)
}

#[test]
fn flatten_makes_one_region() {
    let (_, f) = flattened();
    let regions = regions_on(&f.doc, 0, 0);
    let [(id, tick, len, name, false)] = &regions[..] else {
        panic!("{regions:?}");
    };
    // Over the flattened span (Verse's one bar), named after Verse.
    assert_eq!(
        (*tick, *len, name.as_deref()),
        (4 * Q, 4 * Q, Some("Verse"))
    );
    assert_eq!(
        notes_on(&f.doc, 0, 0),
        vec![(4 * Q, 60, Some(*id)), (5 * Q, 62, Some(*id))]
    );
    assert!(f.report.created.contains(&AnyId::Event(*id)));
    assert!(validate(&f.doc).is_empty(), "{:?}", validate(&f.doc));
}

#[test]
fn reference_playback_is_unchanged() {
    let (d, region) = song_with_a_trimmed_region();
    let a = reference_from_selected(&d, region);
    assert_eq!(played(&a.doc, 0), played(&d, 0), "selected region");
    let d = song_with_a_long_region();
    let a = reference_from_bar_two(&d);
    assert_eq!(played(&a.doc, 0), played(&d, 0), "range");
    let (d, f) = flattened();
    assert_eq!(played(&f.doc, 0), played(&d, 0), "flatten");
}
