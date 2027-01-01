//! Region commands (MIDI regions plan Task 5 onward): a region moves and
//! copies with every event it owns, hidden ones included; automation
//! never moves with it. Trim changes the window and leaves the events;
//! Split cuts a region in two at a tick.

use core_model::automation::AutomationTarget;
use core_model::command::region::{
    JOIN_MIDI_ONLY, JOIN_NEEDS_TWO, JOIN_ONE_TRACK, JOIN_SAME_MUTE, LOOP_MIDI_ONLY,
    NOTHING_TO_SPLIT, SPLIT_EVERY_MAX_PIECES, TOO_MANY_PIECES, UNLOOP_BETWEEN_TO_JOIN,
    UNLOOP_TO_JOIN, UNLOOP_TO_SPLIT,
};
use core_model::command::{
    AudioCmd, Command, DrumCmd, EventCmd, LaneCmd, MediaCmd, RegionCmd, SequenceCmd, apply,
};
use core_model::document::{Document, DocumentRepr, EventLoc};
use core_model::error::ModelError;
use core_model::event::{Event, EventBody, EventSpec, Fade, LoopCount};
use core_model::history::History;
use core_model::ids::{AnyId, EventId, LaneId, MediaId, SeqId, StripId};
use core_model::lane::{InputChannels, LaneInput};
use core_model::midi_region::window;
use core_model::placement::MIDI_ON_AUDIO;
use core_model::query::{flatten, loop_ghosts};
use core_model::selection::ViewFilter;
use core_model::time::{PPQ, Tick};

const Q: i64 = PPQ;
/// One 4/4 bar (the default meter).
const BAR: i64 = 4 * Q;
const S: SeqId = SeqId(0);
const L0: LaneId = LaneId(0);

fn run(d: &Document, c: Command) -> core_model::command::Applied {
    apply(d, &c).unwrap()
}

/// A song "S" with one empty lane.
fn song() -> Document {
    run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .doc
}

fn note(tick: i64, pitch: u8) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 0x8000, Tick(Q)))
}

fn created_events(a: &core_model::command::Applied) -> Vec<EventId> {
    a.report
        .created
        .iter()
        .filter_map(|id| match id {
            AnyId::Event(e) => Some(*e),
            _ => None,
        })
        .collect()
}

/// `specs` inserted on `lane`'s active take; the document and the new ids.
fn insert(d: &Document, lane: LaneId, specs: Vec<EventSpec>) -> (Document, Vec<EventId>) {
    let a = run(
        d,
        Command::Event(EventCmd::Insert {
            seq: S,
            lane,
            events: specs,
        }),
    );
    let ids = created_events(&a);
    (a.doc, ids)
}

/// `d` with `spec` placed on lane 0's active take as it is, owned by
/// `owner` (no command makes a note its region hides).
fn place_owned(d: &Document, spec: EventSpec, owner: EventId) -> (Document, EventId) {
    place(d, spec, Some(owner))
}

/// `d` with `spec` placed on lane 0's active take as it is, owned by
/// `owner` or loose.
fn place(d: &Document, spec: EventSpec, owner: Option<EventId>) -> (Document, EventId) {
    let mut repr = DocumentRepr::from(d.clone());
    let id = EventId(repr.counters.event);
    repr.counters.event += 1;
    let lane = &mut repr.sequences[0].lanes[0];
    let active = lane.active_take;
    let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
    let mut e = spec.with_id(id);
    e.region = owner;
    take.events.insert(e.key(), e);
    (Document::from_parts(repr).unwrap(), id)
}

fn ev(d: &Document, id: EventId) -> Event {
    d.event(id).unwrap().0.clone()
}

/// A song with a one-bar region on lane 0 owning an audible note at `Q`
/// (pitch 36), a hidden note at `BAR + Q` (pitch 38), and an automation
/// point at `Q`. Returns `(doc, region, audible, hidden, automation)`.
fn fixture() -> (Document, EventId, EventId, EventId, EventId) {
    let d = song();
    let (d, ids) = insert(
        &d,
        L0,
        vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(BAR)))],
    );
    let region = ids[0];
    let (d, ids) = insert(&d, L0, vec![note(Q, 36)]);
    assert_eq!(ids.len(), 1, "the note joins the region");
    let audible = ids[0];
    let (d, hidden) = place_owned(&d, note(BAR + Q, 38), region);
    let auto = EventSpec::new(
        Tick(Q),
        EventBody::automation(AutomationTarget::StripFader(StripId(0)), 0.5),
    );
    let (d, ids) = insert(&d, L0, vec![auto]);
    (d, region, audible, hidden, ids[0])
}

/// A new lane named `name`; the document and its id.
fn add_lane(d: &Document, name: &str) -> (Document, LaneId) {
    let a = run(
        d,
        Command::Lane(LaneCmd::Add {
            seq: S,
            name: name.into(),
            index: None,
        }),
    );
    let lane = a
        .report
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        })
        .unwrap();
    (a.doc, lane)
}

#[test]
fn moving_a_region_moves_its_notes_hidden_ones_too_and_not_automation() {
    let (d, region, audible, hidden, auto) = fixture();
    let a = run(
        &d,
        Command::Region(RegionCmd::Move {
            regions: vec![region],
            delta: Tick(2 * BAR),
            to_lane: None,
        }),
    );
    assert_eq!(
        Command::Region(RegionCmd::Move {
            regions: vec![],
            delta: Tick(0),
            to_lane: None
        })
        .name(),
        "Move Region"
    );
    let d = a.doc;
    assert_eq!(
        window(&ev(&d, region)),
        Some((Tick(2 * BAR), Tick(3 * BAR)))
    );
    assert_eq!(ev(&d, audible).tick, Tick(2 * BAR + Q));
    assert_eq!(ev(&d, hidden).tick, Tick(3 * BAR + Q));
    assert_eq!(ev(&d, audible).region, Some(region));
    assert_eq!(ev(&d, hidden).region, Some(region), "hidden stays owned");
    assert_eq!(ev(&d, auto).tick, Tick(Q), "automation stays");
    assert!(a.report.created.is_empty(), "no new region: {:?}", a.report);
}

#[test]
fn copying_a_region_owns_its_copies() {
    let (d, region, _audible, _hidden, auto) = fixture();
    let a = run(
        &d,
        Command::Region(RegionCmd::Copy {
            regions: vec![region],
            delta: Tick(2 * BAR),
            to_lane: None,
        }),
    );
    assert_eq!(
        Command::Region(RegionCmd::Copy {
            regions: vec![],
            delta: Tick(0),
            to_lane: None
        })
        .name(),
        "Copy Region"
    );
    let new = created_events(&a);
    assert_eq!(new.len(), 3, "the region and both notes: {new:?}");
    let d = a.doc;
    let copy = *new
        .iter()
        .find(|id| window(&ev(&d, **id)).is_some())
        .unwrap();
    assert_ne!(copy, region);
    assert_eq!(window(&ev(&d, copy)), Some((Tick(2 * BAR), Tick(3 * BAR))));
    let mut notes: Vec<(i64, Option<EventId>)> = new
        .iter()
        .filter(|id| **id != copy)
        .map(|id| (ev(&d, *id).tick.0, ev(&d, *id).region))
        .collect();
    notes.sort();
    assert_eq!(
        notes,
        vec![(2 * BAR + Q, Some(copy)), (3 * BAR + Q, Some(copy))],
        "the hidden note is copied too, owned by the copy"
    );
    // The originals and the automation are untouched.
    assert_eq!(window(&ev(&d, region)), Some((Tick(0), Tick(BAR))));
    assert_eq!(ev(&d, auto).tick, Tick(Q));
    let copied_points = d
        .all_events()
        .filter(|(_, e)| matches!(e.body, EventBody::Automation { .. }))
        .count();
    assert_eq!(copied_points, 1, "automation is not copied");
}

#[test]
fn moving_a_region_to_a_drum_track_keeps_owners_and_adds_rows() {
    let (d, region, audible, hidden, auto) = fixture();
    let (d, kit) = add_lane(&d, "Kit");
    let d = run(
        &d,
        Command::Drum(DrumCmd::MarkDrumLane {
            seq: S,
            lane: kit,
            drum: true,
        }),
    )
    .doc;
    let d = run(
        &d,
        Command::Lane(LaneCmd::AddTake {
            seq: S,
            lane: kit,
            name: "Take 2".into(),
        }),
    )
    .doc;
    let lane = d.lane(S, kit).unwrap();
    assert_eq!(lane.takes.len(), 2);
    let second = lane.takes[1].id;
    assert_eq!(lane.active_take, second, "the target plays its second take");

    let a = run(
        &d,
        Command::Region(RegionCmd::Move {
            regions: vec![region],
            delta: Tick(BAR),
            to_lane: Some((S, kit)),
        }),
    );
    let d = a.doc;
    for id in [region, audible, hidden] {
        let loc = d.locate(id).unwrap();
        assert_eq!((loc.seq, loc.lane, loc.take), (S, kit, second), "{id:?}");
        assert!(a.report.moved.contains(&AnyId::Event(id)), "{id:?} moved");
    }
    assert_eq!(ev(&d, audible).region, Some(region));
    assert_eq!(ev(&d, hidden).region, Some(region));
    assert_eq!(window(&ev(&d, region)), Some((Tick(BAR), Tick(2 * BAR))));
    assert_eq!(ev(&d, hidden).tick, Tick(2 * BAR + Q));
    let rows: Vec<u8> = d
        .lane(S, kit)
        .unwrap()
        .drum
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| r.note)
        .collect();
    assert!(rows.contains(&36) && rows.contains(&38), "rows {rows:?}");
    assert_eq!(d.locate(auto).unwrap().lane, L0, "automation stays");
}

#[test]
fn a_midi_region_onto_an_audio_track_is_refused() {
    let (d, region, ..) = fixture();
    let (d, audio) = add_lane(&d, "Audio");
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetInput {
            seq: S,
            lane: audio,
            input: Some(LaneInput::Audio {
                channels: InputChannels::Mono(0),
                return_of: None,
            }),
        }),
    )
    .doc;
    for c in [
        RegionCmd::Move {
            regions: vec![region],
            delta: Tick(0),
            to_lane: Some((S, audio)),
        },
        RegionCmd::Copy {
            regions: vec![region],
            delta: Tick(0),
            to_lane: Some((S, audio)),
        },
    ] {
        match apply(&d, &Command::Region(c)) {
            Err(ModelError::Invalid { reason }) => assert_eq!(reason, MIDI_ON_AUDIO),
            other => panic!("expected the refusal, got {other:?}"),
        }
    }
}

#[test]
fn move_undoes_in_one_step() {
    let (d, region, ..) = fixture();
    let (d, other) = add_lane(&d, "Other");
    let mut h = History::new(d.clone());
    h.execute(
        &Command::Region(RegionCmd::Move {
            regions: vec![region],
            delta: Tick(BAR),
            to_lane: Some((S, other)),
        }),
        &ViewFilter::default(),
    )
    .unwrap();
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(h.undo_label(), Some("Move Region"));
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
}

/// Every event with its place and owner, in id order.
fn snapshot(d: &Document) -> Vec<(EventLoc, Event)> {
    let mut out: Vec<(EventLoc, Event)> = d.all_events().map(|(l, e)| (l, e.clone())).collect();
    out.sort_by_key(|(_, e)| e.id);
    out
}

#[test]
fn cross_track_move_and_copy_undo_and_redo_exactly() {
    let (d, region, ..) = fixture();
    let (d, other) = add_lane(&d, "Other");
    for c in [
        RegionCmd::Move {
            regions: vec![region],
            delta: Tick(BAR),
            to_lane: Some((S, other)),
        },
        RegionCmd::Copy {
            regions: vec![region],
            delta: Tick(BAR),
            to_lane: Some((S, other)),
        },
    ] {
        let mut h = History::new(d.clone());
        h.execute(&Command::Region(c.clone()), &ViewFilter::default())
            .unwrap();
        let after = snapshot(h.doc());
        assert_ne!(after, snapshot(&d), "{c:?} changed something");
        let owners_after: Vec<(EventId, Option<EventId>)> =
            after.iter().map(|(_, e)| (e.id, e.region)).collect();
        h.undo().unwrap();
        assert_eq!(snapshot(h.doc()), snapshot(&d), "undo of {c:?}");
        assert_eq!(h.doc(), &d);
        h.redo().unwrap();
        assert_eq!(snapshot(h.doc()), after, "redo of {c:?}");
        let owners: Vec<(EventId, Option<EventId>)> = snapshot(h.doc())
            .iter()
            .map(|(_, e)| (e.id, e.region))
            .collect();
        assert_eq!(owners, owners_after, "owners after redo of {c:?}");
    }
}

/// The notes that play in sequence 0: `(tick, pitch, duration)`.
fn played(d: &Document) -> Vec<(i64, u8, i64)> {
    let mut out: Vec<(i64, u8, i64)> = flatten(d, S, None, &ViewFilter::default())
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

fn trim(region: EventId, start: i64, length: i64) -> Command {
    Command::Region(RegionCmd::Trim {
        region,
        start: Tick(start),
        length: Tick(length),
    })
}

fn split(regions: Vec<EventId>, at: i64) -> Command {
    Command::Region(RegionCmd::Split {
        regions,
        at: Tick(at),
    })
}

fn split_every(region: EventId, every: i64) -> Command {
    Command::Region(RegionCmd::SplitEvery {
        region,
        every: Tick(every),
    })
}

fn refusal(d: &Document, c: Command) -> String {
    match apply(d, &c) {
        Err(ModelError::Invalid { reason }) => reason,
        other => panic!("expected a refusal for {c:?}, got {other:?}"),
    }
}

#[test]
fn trim_hides_without_deleting_and_untrim_brings_back() {
    let (d, region, audible, hidden, _auto) = fixture();
    assert_eq!(trim(region, 0, 1).name(), "Trim Region");
    assert_eq!(played(&d), vec![(Q, 36, Q)]);

    let a = run(&d, trim(region, 2 * Q, BAR - 2 * Q));
    assert!(a.report.created.is_empty() && a.report.removed.is_empty());
    let d = a.doc;
    assert_eq!(window(&ev(&d, region)), Some((Tick(2 * Q), Tick(BAR))));
    assert_eq!(played(&d), vec![], "both notes are hidden");
    for id in [audible, hidden] {
        assert_eq!(ev(&d, id).region, Some(region), "{id:?} stays owned");
    }
    assert_eq!(ev(&d, audible).tick, Tick(Q), "events stay put");
    assert_eq!(ev(&d, hidden).tick, Tick(BAR + Q));

    let d = run(&d, trim(region, 0, 2 * BAR)).doc;
    assert_eq!(window(&ev(&d, region)), Some((Tick(0), Tick(2 * BAR))));
    assert_eq!(played(&d), vec![(Q, 36, Q), (BAR + Q, 38, Q)]);
}

#[test]
fn trim_to_zero_length_is_refused() {
    let (d, region, audible, ..) = fixture();
    assert!(apply(&d, &trim(region, 0, 0)).is_err());
    assert!(apply(&d, &trim(region, Q, -Q)).is_err());
    // Only a MIDI region trims.
    assert!(apply(&d, &trim(audible, 0, BAR)).is_err());
}

/// A two-bar region named "Riff", muted, on lane 0 owning: `a` at 0, `b`
/// at `BAR - Q` for two beats (it crosses `BAR`), `c` at `BAR`, and a
/// hidden `h` at `2 * BAR + Q`. Returns `(doc, region, [a, b, c, h])`.
fn riff() -> (Document, EventId, [EventId; 4]) {
    let d = song();
    let mut spec = EventSpec::new(
        Tick(0),
        EventBody::MidiRegion {
            length: Tick(2 * BAR),
            name: Some("Riff".into()),
            loop_count: LoopCount::Count(1),
            fill_cap: None,
            pattern: None,
        },
    );
    spec.mute = true;
    let (d, ids) = insert(&d, L0, vec![spec]);
    let region = ids[0];
    let long = EventSpec::new(Tick(BAR - Q), EventBody::note(62, 0x8000, Tick(2 * Q)));
    let (d, ids) = insert(&d, L0, vec![note(0, 60), long, note(BAR, 64)]);
    assert_eq!(ids.len(), 3, "no new region: {ids:?}");
    let (d, h) = place_owned(&d, note(2 * BAR + Q, 67), region);
    for id in &ids {
        assert_eq!(ev(&d, *id).region, Some(region));
    }
    (d, region, [ids[0], ids[1], ids[2], h])
}

#[test]
fn split_moves_later_events_right_and_shortens_crossing_notes() {
    let (d, region, [a, b, c, h]) = riff();
    assert_eq!(split(vec![region], BAR).name(), "Split Region");
    let applied = run(&d, split(vec![region], BAR));
    let new = created_events(&applied);
    assert_eq!(new.len(), 1, "only the right region is new: {new:?}");
    let right = new[0];
    assert_ne!(right, region);
    let d = applied.doc;
    assert_eq!(window(&ev(&d, region)), Some((Tick(0), Tick(BAR))));
    assert_eq!(window(&ev(&d, right)), Some((Tick(BAR), Tick(2 * BAR))));
    let r = ev(&d, right);
    assert!(r.mute, "the right region keeps the mute");
    assert_eq!(
        r.body,
        EventBody::MidiRegion {
            length: Tick(BAR),
            name: Some("Riff".into()),
            loop_count: LoopCount::Count(1),
            fill_cap: None,
            pattern: None,
        }
    );
    assert_eq!(
        d.locate(right).unwrap().take,
        d.locate(region).unwrap().take
    );
    assert_eq!(ev(&d, a).region, Some(region));
    assert_eq!(ev(&d, b).region, Some(region));
    assert_eq!(
        ev(&d, c).region,
        Some(right),
        "at the split point goes right"
    );
    assert_eq!(ev(&d, h).region, Some(right), "hidden events go too");
    assert_eq!(ev(&d, h).tick, Tick(2 * BAR + Q));
    match ev(&d, b).body {
        EventBody::Note { duration, .. } => assert_eq!(duration, Tick(Q), "cut at the split"),
        ref other => panic!("{other:?}"),
    }
    let notes = d
        .all_events()
        .filter(|(_, e)| matches!(e.body, EventBody::Note { .. }))
        .count();
    assert_eq!(notes, 4, "no note is made on the right");
}

/// A region `[BAR, 3 * BAR)` owning a hidden note at 0 that runs two bars
/// and a beat (it crosses `2 * BAR`). Returns `(doc, region, hidden)`.
fn hidden_crossing() -> (Document, EventId, EventId) {
    let d = song();
    let (d, ids) = insert(
        &d,
        L0,
        vec![EventSpec::new(
            Tick(BAR),
            EventBody::midi_region(Tick(2 * BAR)),
        )],
    );
    let region = ids[0];
    let long = EventSpec::new(Tick(0), EventBody::note(70, 0x8000, Tick(2 * BAR + Q)));
    let (d, hidden) = place_owned(&d, long, region);
    assert_eq!(played(&d), vec![], "the note is hidden");
    (d, region, hidden)
}

#[test]
fn split_keeps_the_length_of_a_hidden_note_crossing_the_cut() {
    for cmd in [|r| split(vec![r], 2 * BAR), |r| split_every(r, BAR)] {
        let (d, region, hidden) = hidden_crossing();
        let d = run(&d, cmd(region)).doc;
        assert_eq!(ev(&d, hidden).region, Some(region));
        assert_eq!(ev(&d, hidden).tick, Tick(0));
        assert_eq!(duration_of(&d, hidden), Tick(2 * BAR + Q), "not shortened");
        assert_eq!(played(&d), vec![], "still hidden");
        // Trimming the left piece open shows the note at its full length.
        let d = run(&d, trim(region, 0, 3 * BAR)).doc;
        assert_eq!(played(&d), vec![(0, 70, 2 * BAR + Q)]);
    }
}

#[test]
fn split_outside_the_open_interval_says_nothing_to_split() {
    let (d, region, ..) = riff();
    for at in [0, 2 * BAR, 3 * BAR] {
        assert_eq!(
            refusal(&d, split(vec![region], at)),
            NOTHING_TO_SPLIT,
            "at {at}"
        );
    }
    assert_eq!(NOTHING_TO_SPLIT, "Nothing to split here");
    // R7: SplitEvery needs a piece of at least one tick, shorter than
    // the region.
    for every in [0, -Q, 2 * BAR, 3 * BAR] {
        assert_eq!(
            refusal(&d, split_every(region, every)),
            NOTHING_TO_SPLIT,
            "every {every}"
        );
    }
}

#[test]
fn split_of_a_looped_region_is_refused_with_words() {
    let (d, plain, ..) = riff();
    let mut looped = Vec::new();
    let mut d = d;
    for (i, count) in [LoopCount::Count(2), LoopCount::Fill]
        .into_iter()
        .enumerate()
    {
        let spec = EventSpec::new(
            Tick((4 + 2 * i as i64) * BAR),
            EventBody::MidiRegion {
                length: Tick(BAR),
                name: None,
                loop_count: count,
                fill_cap: None,
                pattern: None,
            },
        );
        let (next, ids) = insert(&d, L0, vec![spec]);
        d = next;
        looped.push(ids[0]);
    }
    assert_eq!(UNLOOP_TO_SPLIT, "Unloop the region to split it");
    for l in &looped {
        let start = ev(&d, *l).tick.0;
        assert_eq!(refusal(&d, split(vec![*l], start + Q)), UNLOOP_TO_SPLIT);
        // Even when the cut misses it, a looped region in the list refuses.
        assert_eq!(refusal(&d, split(vec![plain, *l], BAR)), UNLOOP_TO_SPLIT);
        assert_eq!(refusal(&d, split_every(*l, Q)), UNLOOP_TO_SPLIT);
    }
}

/// A song whose lane 0 holds an audio region `[0, 2 s)` at 120 bpm (two
/// bars, 48 kHz media) and whose lane "Keys" holds a two-bar MIDI region
/// with a note in each bar. Returns `(doc, audio region, midi region)`.
fn mixed() -> (Document, EventId, EventId) {
    let d = song();
    let d = run(
        &d,
        Command::Media(MediaCmd::Add {
            path: "Media/a.caf".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 480_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    )
    .doc;
    let a = run(
        &d,
        Command::Audio(AudioCmd::Insert {
            seq: S,
            lane: L0,
            tick: Tick(0),
            media: MediaId(0),
            source_offset: 0,
            length: 4 * 48_000,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
        }),
    );
    let audio = created_events(&a)[0];
    let (d, keys) = add_lane(&a.doc, "Keys");
    let (d, ids) = insert(
        &d,
        keys,
        vec![EventSpec::new(
            Tick(0),
            EventBody::midi_region(Tick(2 * BAR)),
        )],
    );
    let midi = ids[0];
    let (d, notes) = insert(&d, keys, vec![note(0, 60), note(BAR, 62)]);
    for n in notes {
        assert_eq!(ev(&d, n).region, Some(midi));
    }
    (d, audio, midi)
}

/// The regions (audio and MIDI) on a lane: `(start, id)` in time order.
fn regions_on(d: &Document, lane: LaneId) -> Vec<(Tick, EventId)> {
    let mut out: Vec<(Tick, EventId)> = d
        .all_events()
        .filter(|(l, e)| {
            l.lane == lane
                && matches!(
                    e.body,
                    EventBody::MidiRegion { .. } | EventBody::AudioRegion { .. }
                )
        })
        .map(|(_, e)| (e.tick, e.id))
        .collect();
    out.sort();
    out
}

#[test]
fn split_of_mixed_audio_and_midi_selection_is_one_undo_step() {
    let (d, audio, midi) = mixed();
    let keys = d.locate(midi).unwrap().lane;
    let mut h = History::new(d.clone());
    let report = h
        .execute(&split(vec![audio, midi], BAR), &ViewFilter::default())
        .unwrap();
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(h.undo_label(), Some("Split Region"));
    assert_eq!(report.created.len(), 2, "{report:?}");
    let after = h.doc().clone();
    let audio_parts = regions_on(&after, L0);
    assert_eq!(audio_parts.len(), 2, "{audio_parts:?}");
    assert_eq!(audio_parts[1].0, Tick(BAR));
    match &ev(&after, audio).body {
        EventBody::AudioRegion { length, .. } => assert_eq!(*length, 48_000 * 2),
        other => panic!("{other:?}"),
    }
    let midi_parts = regions_on(&after, keys);
    assert_eq!(midi_parts.len(), 2, "{midi_parts:?}");
    assert_eq!(window(&ev(&after, midi)), Some((Tick(0), Tick(BAR))));
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
    h.redo().unwrap();
    assert_eq!(h.doc(), &after);
}

#[test]
fn split_every_makes_equal_pieces() {
    let d = song();
    let (d, ids) = insert(
        &d,
        L0,
        vec![EventSpec::new(
            Tick(0),
            EventBody::midi_region(Tick(4 * BAR)),
        )],
    );
    let region = ids[0];
    let (d, notes) = insert(
        &d,
        L0,
        (0..4u8).map(|i| note(i64::from(i) * BAR, 60 + i)).collect(),
    );
    assert_eq!(split_every(region, BAR).name(), "Split Region");
    let a = run(&d, split_every(region, BAR));
    assert_eq!(created_events(&a).len(), 3);
    let d = a.doc;
    let parts = regions_on(&d, L0);
    assert_eq!(parts.len(), 4, "{parts:?}");
    for (i, (start, id)) in parts.iter().enumerate() {
        let i = i as i64;
        assert_eq!(
            window(&ev(&d, *id)),
            Some((Tick(i * BAR), Tick((i + 1) * BAR))),
            "piece {i}"
        );
        assert_eq!(*start, Tick(i * BAR));
    }
    assert_eq!(parts[0].1, region, "the first piece is the region itself");
    for (n, (_, id)) in notes.iter().zip(&parts) {
        assert_eq!(ev(&d, *n).region, Some(*id));
    }
    assert_eq!(played(&d).len(), 4);
}

#[test]
fn split_every_cuts_audio_regions_too() {
    let (d, audio, _) = mixed();
    let a = run(&d, split_every(audio, Q));
    let parts = regions_on(&a.doc, L0);
    let starts: Vec<i64> = parts.iter().map(|(t, _)| t.0).collect();
    assert_eq!(starts, (0..8).map(|i| i * Q).collect::<Vec<_>>());
}

/// A song with one MIDI region of `length` ticks at 0 on lane 0.
fn one_region(length: i64) -> (Document, EventId) {
    let (d, ids) = insert(
        &song(),
        L0,
        vec![EventSpec::new(
            Tick(0),
            EventBody::midi_region(Tick(length)),
        )],
    );
    (d, ids[0])
}

#[test]
fn split_every_makes_up_to_256_pieces() {
    assert_eq!(SPLIT_EVERY_MAX_PIECES, 256);
    let (d, region) = one_region(256 * 10);
    let a = run(&d, split_every(region, 10));
    assert_eq!(created_events(&a).len(), 255);
    assert_eq!(regions_on(&a.doc, L0).len(), 256);
}

#[test]
fn split_every_past_256_pieces_is_refused_and_changes_nothing() {
    assert_eq!(TOO_MANY_PIECES, "too many pieces: at most 256 per region");
    // 257 pieces: 256 whole ones and a one-tick tail.
    let (d, region) = one_region(256 * 10 + 1);
    let mut h = History::new(d.clone());
    match h.execute(&split_every(region, 10), &ViewFilter::default()) {
        Err(ModelError::Invalid { reason }) => assert_eq!(reason, TOO_MANY_PIECES),
        other => panic!("expected the refusal, got {other:?}"),
    }
    assert_eq!(h.doc(), &d);
    assert_eq!(h.undo_depth(), 0);
}

#[test]
fn split_every_one_tick_on_a_long_audio_region_is_refused() {
    let (d, audio, _) = mixed();
    assert_eq!(refusal(&d, split_every(audio, 1)), TOO_MANY_PIECES);
}

// Task 7: region ids in the generic event commands; Insert and Rename.

/// `d` with a new track "Audio" that takes an audio input; its id.
fn audio_lane(d: &Document) -> (Document, LaneId) {
    let (d, audio) = add_lane(d, "Audio");
    let d = run(
        &d,
        Command::Lane(LaneCmd::SetInput {
            seq: S,
            lane: audio,
            input: Some(LaneInput::Audio {
                channels: InputChannels::Mono(0),
                return_of: None,
            }),
        }),
    )
    .doc;
    (d, audio)
}

fn pitch_of(d: &Document, id: EventId) -> u8 {
    match ev(d, id).body {
        EventBody::Note { pitch, .. } => pitch,
        b => panic!("{b:?}"),
    }
}

fn velocity_of(d: &Document, id: EventId) -> u16 {
    match ev(d, id).body {
        EventBody::Note { velocity, .. } => velocity,
        b => panic!("{b:?}"),
    }
}

fn duration_of(d: &Document, id: EventId) -> Tick {
    match ev(d, id).body {
        EventBody::Note { duration, .. } => duration,
        b => panic!("{b:?}"),
    }
}

fn region_name(d: &Document, id: EventId) -> Option<String> {
    match ev(d, id).body {
        EventBody::MidiRegion { name, .. } | EventBody::AudioRegion { name, .. } => name,
        b => panic!("{b:?}"),
    }
}

#[test]
fn deleting_a_region_deletes_its_hidden_notes_too() {
    let (d, region, audible, hidden, auto) = fixture();
    let mut h = History::new(d.clone());
    h.execute(
        &Command::Event(EventCmd::Delete {
            events: vec![region],
        }),
        &ViewFilter::default(),
    )
    .unwrap();
    let after = h.doc().clone();
    for id in [region, audible, hidden] {
        assert!(after.event(id).is_err(), "{id:?} is deleted");
    }
    assert!(after.event(auto).is_ok(), "automation stays");
    assert_eq!(h.undo_depth(), 1);
    h.undo().unwrap();
    assert_eq!(h.doc(), &d, "one undo brings all of it back");

    // Deleting an owned note alone keeps the region and its other notes.
    let d2 = run(
        &d,
        Command::Event(EventCmd::Delete {
            events: vec![audible],
        }),
    )
    .doc;
    assert!(d2.event(audible).is_err());
    assert_eq!(ev(&d2, hidden).region, Some(region));
    assert!(d2.event(region).is_ok());

    // The report names every event the delete took.
    let a = run(
        &d,
        Command::Event(EventCmd::Delete {
            events: vec![region, audible],
        }),
    );
    let mut removed = a.report.removed.clone();
    removed.sort();
    let mut want = vec![
        AnyId::Event(region),
        AnyId::Event(audible),
        AnyId::Event(hidden),
    ];
    want.sort();
    assert_eq!(removed, want);
}

#[test]
fn transpose_on_a_selected_region_skips_hidden_notes() {
    use core_model::command::{Context, apply_in};
    use core_model::modify::{Modify, Transpose};
    use core_model::rule::SelectMode;
    use core_model::selection::Selection;

    let (d, region, audible, hidden, _auto) = fixture();
    let sel = Selection {
        time_range: None,
        lanes: [(S, L0)].into_iter().collect(),
        events: [region].into_iter().collect(),
    };
    let a = apply_in(
        &d,
        Context {
            selection: &sel,
            filter: &ViewFilter::default(),
        },
        &Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(Modify::Transpose(Transpose::Interval { semitones: 2 })),
            to_copy: false,
        },
    )
    .unwrap();
    assert_eq!(pitch_of(&a.doc, audible), 38, "the audible note moves up");
    assert_eq!(pitch_of(&a.doc, hidden), 38, "the hidden note stays");
    assert_eq!(
        ev(&a.doc, region),
        ev(&d, region),
        "the region is unchanged"
    );
    let selected: Vec<EventId> = a.selection.unwrap().events.into_iter().collect();
    assert!(selected.contains(&region), "the region stays selected");

    // The event commands act on owned audible events only.
    let cmds = [
        EventCmd::SetPitch {
            events: vec![region],
            pitch: 50,
        },
        EventCmd::TransposeInScale {
            events: vec![region],
            steps: 1,
            root: 0,
            mask: 0x0fff,
        },
    ];
    for c in cmds {
        let d2 = run(&d, Command::Event(c.clone())).doc;
        assert_ne!(pitch_of(&d2, audible), 36, "{c:?} changes the audible note");
        assert_eq!(pitch_of(&d2, hidden), 38, "{c:?} skips the hidden note");
    }
    let d2 = run(
        &d,
        Command::Event(EventCmd::SetVelocity {
            events: vec![region],
            velocity: 7,
        }),
    )
    .doc;
    assert_eq!(velocity_of(&d2, audible), 7);
    assert_eq!(velocity_of(&d2, hidden), 0x8000);
    for c in [
        EventCmd::SetDuration {
            events: vec![region],
            duration: Tick(Q / 2),
        },
        EventCmd::Resize {
            events: vec![region],
            delta: Tick(-Q / 2),
        },
    ] {
        let d2 = run(&d, Command::Event(c.clone())).doc;
        assert_eq!(duration_of(&d2, audible), Tick(Q / 2), "{c:?}");
        assert_eq!(duration_of(&d2, hidden), Tick(Q), "{c:?} skips hidden");
        assert_eq!(window(&ev(&d2, region)), window(&ev(&d, region)));
    }
}

#[test]
fn moving_or_nudging_a_region_by_event_commands_carries_hidden_notes() {
    let (d, region, audible, hidden, auto) = fixture();
    for c in [
        EventCmd::Move {
            events: vec![region],
            delta: Tick(BAR),
            to_lane: None,
        },
        EventCmd::Nudge {
            events: vec![region],
            ticks: Tick(BAR),
            semitones: 0,
        },
    ] {
        let d2 = run(&d, Command::Event(c.clone())).doc;
        assert_eq!(window(&ev(&d2, region)), Some((Tick(BAR), Tick(2 * BAR))));
        assert_eq!(ev(&d2, audible).tick, Tick(BAR + Q), "{c:?}");
        assert_eq!(ev(&d2, hidden).tick, Tick(2 * BAR + Q), "{c:?}");
        assert_eq!(ev(&d2, audible).region, Some(region), "{c:?}");
        assert_eq!(ev(&d2, hidden).region, Some(region), "{c:?} still hidden");
        assert_eq!(ev(&d2, auto).tick, Tick(Q), "automation stays");
        assert_eq!(played(&d2), vec![(BAR + Q, 36, Q)]);
    }
    // Onto another track: carried with their owner.
    let (d, other) = add_lane(&d, "Other");
    let d2 = run(
        &d,
        Command::Event(EventCmd::Move {
            events: vec![region],
            delta: Tick(0),
            to_lane: Some((S, other)),
        }),
    )
    .doc;
    for id in [region, audible, hidden] {
        assert_eq!(d2.locate(id).unwrap().lane, other, "{id:?}");
    }
    assert_eq!(ev(&d2, hidden).region, Some(region));
    // Never onto an audio track.
    let (d, audio) = audio_lane(&d);
    let c = Command::Event(EventCmd::Move {
        events: vec![region],
        delta: Tick(0),
        to_lane: Some((S, audio)),
    });
    assert_eq!(refusal(&d, c), MIDI_ON_AUDIO);
}

#[test]
fn duplicate_of_a_region_owns_its_copies() {
    let (d, region, audible, hidden, _auto) = fixture();
    let a = run(
        &d,
        Command::Event(EventCmd::Duplicate {
            events: vec![region],
            ticks: Tick(BAR),
            semitones: 0,
        }),
    );
    let made = created_events(&a);
    let d2 = a.doc;
    assert_eq!(made.len(), 3, "the region and both notes: {made:?}");
    let copy = made
        .iter()
        .copied()
        .find(|id| window(&ev(&d2, *id)).is_some())
        .expect("a region copy");
    assert_eq!(window(&ev(&d2, copy)), Some((Tick(BAR), Tick(2 * BAR))));
    let mut notes: Vec<(Tick, u8, Option<EventId>)> = made
        .iter()
        .filter(|id| **id != copy)
        .map(|id| (ev(&d2, *id).tick, pitch_of(&d2, *id), ev(&d2, *id).region))
        .collect();
    notes.sort();
    assert_eq!(
        notes,
        vec![
            (Tick(BAR + Q), 36, Some(copy)),
            (Tick(2 * BAR + Q), 38, Some(copy)),
        ]
    );
    // The sources keep their owner and place.
    assert_eq!(ev(&d2, audible), ev(&d, audible));
    assert_eq!(ev(&d2, hidden), ev(&d, hidden));
    assert_eq!(played(&d2), vec![(Q, 36, Q), (BAR + Q, 36, Q)]);
}

fn insert_region(
    lane: LaneId,
    tick: i64,
    length: i64,
    name: Option<&str>,
    events: Vec<EventSpec>,
) -> Command {
    Command::Region(RegionCmd::Insert {
        seq: S,
        lane,
        tick: Tick(tick),
        length: Tick(length),
        name: name.map(str::to_owned),
        events,
    })
}

#[test]
fn insert_region_owns_its_events_and_refuses_events_outside() {
    let d = song();
    let c = insert_region(L0, BAR, BAR, Some("  Verse "), vec![note(BAR, 60)]);
    assert_eq!(c.name(), "Insert Region");
    let mut h = History::new(d.clone());
    h.execute(&c, &ViewFilter::default()).unwrap();
    assert_eq!(h.undo_depth(), 1);
    let d2 = h.doc().clone();
    let regions: Vec<(Tick, EventId)> = regions_on(&d2, L0);
    assert_eq!(regions.len(), 1, "one region and no other");
    let region = regions[0].1;
    assert_eq!(window(&ev(&d2, region)), Some((Tick(BAR), Tick(2 * BAR))));
    assert_eq!(region_name(&d2, region).as_deref(), Some("Verse"));
    let notes: Vec<Event> = d2
        .all_events()
        .filter(|(_, e)| matches!(e.body, EventBody::Note { .. }))
        .map(|(_, e)| e.clone())
        .collect();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].region, Some(region));
    assert_eq!(played(&d2), vec![(BAR, 60, Q)]);

    // A note ending past the end is cut, not refused; text is owned too.
    let a = run(
        &d,
        insert_region(
            L0,
            0,
            BAR,
            None,
            vec![
                note(BAR - Q / 2, 61),
                EventSpec::new(
                    Tick(0),
                    EventBody::Text {
                        kind: core_model::event::TextKind::Text,
                        text: "hi".into(),
                    },
                ),
            ],
        ),
    );
    let ids = created_events(&a);
    let r = ids
        .iter()
        .copied()
        .find(|id| window(&ev(&a.doc, *id)).is_some())
        .unwrap();
    for id in ids.iter().filter(|id| **id != r) {
        assert_eq!(ev(&a.doc, *id).region, Some(r), "{id:?}");
    }
    assert_eq!(region_name(&a.doc, r), None);

    // Outside the window, or not ownable: refused, nothing changes.
    for events in [
        vec![note(2 * BAR, 60)],
        vec![note(BAR - 1, 60)],
        vec![
            note(BAR, 60),
            EventSpec::new(
                Tick(BAR),
                EventBody::automation(AutomationTarget::StripFader(StripId(0)), 0.5),
            ),
        ],
    ] {
        assert!(
            apply(&d, &insert_region(L0, BAR, BAR, None, events.clone())).is_err(),
            "{events:?}"
        );
    }
    assert!(apply(&d, &insert_region(L0, 0, 0, None, vec![])).is_err());

    // No events: an empty region.
    let d3 = run(&d, insert_region(L0, 0, BAR, Some("Empty"), vec![])).doc;
    let regions = regions_on(&d3, L0);
    assert_eq!(regions.len(), 1);
    assert_eq!(region_name(&d3, regions[0].1).as_deref(), Some("Empty"));
    assert_eq!(d3.all_events().count(), 1);

    // A drum track gains rows for the new notes.
    let (d4, kit) = add_lane(&d, "Kit");
    let d4 = run(
        &d4,
        Command::Drum(DrumCmd::MarkDrumLane {
            seq: S,
            lane: kit,
            drum: true,
        }),
    )
    .doc;
    let d4 = run(&d4, insert_region(kit, 0, BAR, None, vec![note(0, 42)])).doc;
    let rows: Vec<u8> = d4
        .lane(S, kit)
        .unwrap()
        .drum
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| r.note)
        .collect();
    assert!(rows.contains(&42), "rows {rows:?}");

    // Never onto an audio track.
    let (d5, audio) = audio_lane(&d);
    assert_eq!(
        refusal(&d5, insert_region(audio, 0, BAR, None, vec![])),
        MIDI_ON_AUDIO
    );
}

#[test]
fn rename_trims_and_clears() {
    let (d, audio, midi) = mixed();
    let rename = |region: EventId, name: Option<&str>| {
        Command::Region(RegionCmd::SetName {
            region,
            name: name.map(str::to_owned),
        })
    };
    assert_eq!(rename(midi, None).name(), "Rename Region");
    for region in [midi, audio] {
        let d2 = run(&d, rename(region, Some("  Chorus  "))).doc;
        assert_eq!(region_name(&d2, region).as_deref(), Some("Chorus"));
        let d3 = run(&d2, rename(region, Some("   "))).doc;
        assert_eq!(region_name(&d3, region), None, "blank clears");
        let d3 = run(&d2, rename(region, None)).doc;
        assert_eq!(region_name(&d3, region), None, "none clears");
        assert!(
            apply(&d2, &rename(region, Some("a\u{7}b"))).is_err(),
            "a control character is refused"
        );
    }
    // Only regions rename.
    let note = d
        .all_events()
        .find(|(_, e)| matches!(e.body, EventBody::Note { .. }))
        .map(|(_, e)| e.id)
        .unwrap();
    assert!(apply(&d, &rename(note, Some("x"))).is_err());
}

#[test]
fn mute_on_a_region_silences_it_in_flatten() {
    let (d, region, audible, hidden, _auto) = fixture();
    assert_eq!(played(&d), vec![(Q, 36, Q)]);
    let c = Command::Event(EventCmd::SetMute {
        events: vec![region],
        mute: true,
    });
    let d2 = run(&d, c).doc;
    assert!(ev(&d2, region).mute);
    assert!(!ev(&d2, audible).mute, "the notes keep their own mute");
    assert!(!ev(&d2, hidden).mute);
    assert_eq!(played(&d2), vec![], "a muted region plays nothing");
    let d3 = run(
        &d2,
        Command::Event(EventCmd::SetMute {
            events: vec![region],
            mute: false,
        }),
    )
    .doc;
    assert_eq!(played(&d3), vec![(Q, 36, Q)]);
}

/// Whether `d`'s derived indexes (event locations, the region index)
/// match a fresh build from its stored parts.
fn assert_index_in_sync(d: &Document, what: &str) {
    let rebuilt = Document::from_parts(DocumentRepr::from(d.clone())).unwrap();
    assert!(
        &rebuilt == d,
        "the derived index is out of sync after {what}"
    );
}

/// The fixture plus a second region owning a note at `2 * BAR + Q`
/// (pitch 40) and a loose note at `4 * BAR` (pitch 41). Returns the doc,
/// the fixture's ids, and `(other region, its note, loose note)`.
fn fixture_with_neighbours() -> (Document, [EventId; 4], (EventId, EventId, EventId)) {
    let (d, region, audible, hidden, auto) = fixture();
    let (d, ids) = insert(&d, L0, vec![note(2 * BAR + Q, 40)]);
    let other_note = *ids
        .iter()
        .find(|id| matches!(ev(&d, **id).body, EventBody::Note { .. }))
        .unwrap();
    let other = ev(&d, other_note).region.expect("the note gets a region");
    assert_ne!(other, region);
    let (d, loose) = place(&d, note(4 * BAR, 41), None);
    (
        d,
        [region, audible, hidden, auto],
        (other, other_note, loose),
    )
}

fn select_and_modify(
    h: &mut History,
    events: &[EventId],
    modify: core_model::modify::Modify,
    to_copy: bool,
) {
    use core_model::rule::SelectMode;
    use core_model::selection::Selection;
    h.set_selection(Selection {
        time_range: None,
        lanes: [(S, L0)].into_iter().collect(),
        events: events.iter().copied().collect(),
    });
    h.execute(
        &Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(modify),
            to_copy,
        },
        &ViewFilter::default(),
    )
    .unwrap();
}

/// Undo restores `before` exactly and redo restores `after` exactly, the
/// derived index in sync each time.
fn undo_redo_exactly(h: &mut History, before: &Document, after: &Document, what: &str) {
    h.undo().unwrap();
    assert!(h.doc() == before, "undo of {what}");
    assert_index_in_sync(h.doc(), &format!("undo of {what}"));
    h.redo().unwrap();
    assert!(h.doc() == after, "redo of {what}");
    assert_eq!(snapshot(h.doc()), snapshot(after), "redo of {what}");
    assert_index_in_sync(h.doc(), &format!("redo of {what}"));
}

#[test]
fn modify_delete_on_a_selected_region_takes_its_hidden_notes_and_nothing_else() {
    use core_model::modify::Modify;
    let (d, [region, audible, hidden, auto], (other, other_note, loose)) =
        fixture_with_neighbours();
    let mut h = History::new(d.clone());
    select_and_modify(&mut h, &[region], Modify::Delete, false);
    let after = h.doc().clone();
    for id in [region, audible, hidden] {
        assert!(after.event(id).is_err(), "{id:?} is deleted");
    }
    for id in [auto, other, other_note, loose] {
        assert_eq!(ev(&after, id), ev(&d, id), "{id:?} is untouched");
    }
    assert_eq!(ev(&after, other_note).region, Some(other));
    assert_eq!(ev(&after, loose).region, None, "the loose note stays loose");
    assert!(
        !h.selection().events.contains(&region),
        "the deleted region is not selected"
    );
    assert_eq!(h.undo_depth(), 1);
    assert_index_in_sync(&after, "the delete");
    undo_redo_exactly(&mut h, &d, &after, "Modify Delete on a region");
}

#[test]
fn modify_to_copy_on_a_selected_region_copies_its_audible_notes_only() {
    use core_model::modify::{Modify, Transpose};
    let (d, [region, audible, hidden, auto], (other, other_note, loose)) =
        fixture_with_neighbours();
    let mut h = History::new(d.clone());
    select_and_modify(
        &mut h,
        &[region],
        Modify::Transpose(Transpose::Interval { semitones: 2 }),
        true,
    );
    let after = h.doc().clone();
    let before_ids: Vec<EventId> = snapshot(&d).iter().map(|(_, e)| e.id).collect();
    let made: Vec<EventId> = snapshot(&after)
        .iter()
        .map(|(_, e)| e.id)
        .filter(|id| !before_ids.contains(id))
        .collect();
    assert_eq!(made.len(), 1, "one copy, of the audible note: {made:?}");
    let copy = made[0];
    assert_eq!(ev(&after, copy).tick, Tick(Q));
    assert_eq!(pitch_of(&after, copy), 38, "the copy is transposed");
    assert_eq!(
        ev(&after, copy).region,
        Some(region),
        "the copy keeps the region"
    );
    for id in [region, audible, hidden, auto, other, other_note, loose] {
        assert_eq!(ev(&after, id), ev(&d, id), "{id:?} is untouched");
    }
    let selected: Vec<EventId> = h.selection().events.iter().copied().collect();
    assert_eq!(selected, vec![copy], "the selection is the copies alone");
    assert_index_in_sync(&after, "the copy");
    undo_redo_exactly(&mut h, &d, &after, "a to-copy transpose on a region");
}

// Task 9 fix round 1: a region ⌥-dragged onto another track together with
// a reference or a loose event on its own track (Select All, then
// ⌥-drag) is one Region Copy naming them all. The region copies with
// every note it owns, hidden ones too; the others copy as events.

/// [`fixture`] plus a second sequence "T", a reference to it on lane 0 at
/// bar 3, a loose note (pitch 40) at bar 5 and an empty lane "Other".
/// Returns `(doc, region, reference, loose, other)`.
fn mixed_fixture() -> (Document, EventId, EventId, EventId, LaneId) {
    let (d, region, _, _, _) = fixture();
    let a = run(&d, Command::Sequence(SequenceCmd::New { name: "T".into() }));
    let t = a
        .report
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Seq(s) => Some(*s),
            _ => None,
        })
        .unwrap();
    let reference = EventSpec::new(
        Tick(2 * BAR),
        EventBody::Reference {
            seq: t,
            length: Some(Tick(BAR)),
            loop_count: LoopCount::Count(1),
            transpose: 0,
        },
    );
    let (d, ids) = insert(&a.doc, L0, vec![reference]);
    let reference = ids[0];
    let (d, loose) = place(&d, note(4 * BAR, 40), None);
    let (d, other) = add_lane(&d, "Other");
    (d, region, reference, loose, other)
}

/// Lane `lane`'s active take of S: its notes as `(tick, pitch, owner is a
/// MIDI region)`, sorted, and how many references and MIDI regions it has.
fn lane_summary(d: &Document, lane: LaneId) -> (Vec<(i64, u8, bool)>, usize, usize) {
    let l = d.lane(S, lane).unwrap();
    let take = l.takes.iter().find(|t| t.id == l.active_take).unwrap();
    let events: Vec<&Event> = take.events.values().collect();
    let is_region = |id: EventId| {
        events
            .iter()
            .any(|e| e.id == id && matches!(e.body, EventBody::MidiRegion { .. }))
    };
    let mut notes: Vec<(i64, u8, bool)> = events
        .iter()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => {
                Some((e.tick.0, pitch, e.region.is_some_and(is_region)))
            }
            _ => None,
        })
        .collect();
    notes.sort_unstable();
    let count = |f: fn(&EventBody) -> bool| events.iter().filter(|e| f(&e.body)).count();
    (
        notes,
        count(|b| matches!(b, EventBody::Reference { .. })),
        count(|b| matches!(b, EventBody::MidiRegion { .. })),
    )
}

#[test]
fn a_region_copied_with_a_reference_and_a_loose_note_onto_another_track_keeps_every_note() {
    let (d, region, reference, loose, other) = mixed_fixture();
    let before = lane_summary(&d, L0);
    let a = apply(
        &d,
        &Command::Region(RegionCmd::Copy {
            regions: vec![region, reference, loose],
            delta: Tick(BAR),
            to_lane: Some((S, other)),
        }),
    )
    .expect("a region copied together with other events");
    assert_eq!(
        lane_summary(&a.doc, L0),
        before,
        "the original is unchanged"
    );
    let (notes, references, regions) = lane_summary(&a.doc, other);
    assert_eq!(
        notes,
        [
            (BAR + Q, 36, true),
            (2 * BAR + Q, 38, true),
            (5 * BAR, 40, true),
        ],
        "every note, the hidden one too; the loose note gets a region"
    );
    assert_eq!(references, 1);
    assert!(regions >= 1);
    // The copied region still hides the hidden note.
    let l = a.doc.lane(S, other).unwrap();
    let take = l.takes.iter().find(|t| t.id == l.active_take).unwrap();
    let copy = take
        .events
        .values()
        .find(|e| e.tick == Tick(BAR) && matches!(e.body, EventBody::MidiRegion { .. }))
        .expect("the region's copy");
    assert_eq!(window(copy), Some((Tick(BAR), Tick(2 * BAR))));
    // In its own track: the same, beside the originals.
    let a = apply(
        &d,
        &Command::Region(RegionCmd::Copy {
            regions: vec![region, reference, loose],
            delta: Tick(8 * BAR),
            to_lane: None,
        }),
    )
    .unwrap();
    let (notes, references, _) = lane_summary(&a.doc, L0);
    assert_eq!(notes.len(), 6, "{notes:?}");
    assert_eq!(references, 2);
}

#[test]
fn a_region_moved_with_a_reference_and_a_loose_note_onto_another_track_keeps_every_note() {
    // The move path: one Event Move expands the region.
    let (d, region, reference, loose, other) = mixed_fixture();
    let a = run(
        &d,
        Command::Event(EventCmd::Move {
            events: vec![region, reference, loose],
            delta: Tick(BAR),
            to_lane: Some((S, other)),
        }),
    );
    let (notes, references, _) = lane_summary(&a.doc, other);
    assert_eq!(
        notes.iter().map(|n| (n.0, n.1)).collect::<Vec<_>>(),
        [(BAR + Q, 36), (2 * BAR + Q, 38), (5 * BAR, 40)]
    );
    assert_eq!(references, 1);
    let (left, references, regions) = lane_summary(&a.doc, L0);
    assert!(left.is_empty() && references == 0 && regions == 0);
}

// Task 18: Loop.

fn set_loop(regions: Vec<EventId>, loop_count: LoopCount) -> Command {
    Command::Region(RegionCmd::SetLoop {
        regions,
        loop_count,
    })
}

fn loop_of(d: &Document, id: EventId) -> LoopCount {
    match ev(d, id).body {
        EventBody::MidiRegion { loop_count, .. } => loop_count,
        b => panic!("{b:?}"),
    }
}

#[test]
fn set_loop_repeats_and_off_restores() {
    let (d, region, audible, hidden, _auto) = fixture();
    assert_eq!(
        set_loop(vec![region], LoopCount::Count(2)).name(),
        "Loop Region"
    );
    let mut h = History::new(d.clone());
    h.execute(
        &set_loop(vec![region], LoopCount::Count(3)),
        &ViewFilter::default(),
    )
    .unwrap();
    let looped = h.doc().clone();
    assert_eq!(loop_of(&looped, region), LoopCount::Count(3));
    assert_eq!(
        played(&looped),
        vec![(Q, 36, Q), (BAR + Q, 36, Q), (2 * BAR + Q, 36, Q)],
        "three passes; the hidden note stays hidden"
    );
    for id in [audible, hidden] {
        assert_eq!(ev(&looped, id), ev(&d, id), "the notes are untouched");
    }
    // Off is a count of one: the song plays as before.
    h.execute(
        &set_loop(vec![region], LoopCount::Count(1)),
        &ViewFilter::default(),
    )
    .unwrap();
    assert_eq!(h.doc(), &d);
    // One undo step each.
    h.undo().unwrap();
    assert_eq!(h.doc(), &looped);
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
    // A zero or an over-large count is refused.
    assert!(apply(&d, &set_loop(vec![region], LoopCount::Count(0))).is_err());
    assert!(
        apply(
            &d,
            &set_loop(
                vec![region],
                LoopCount::Count(core_model::rules::MAX_LOOPS + 1)
            )
        )
        .is_err()
    );
    assert!(apply(&d, &set_loop(vec![], LoopCount::Count(2))).is_err());
    // A note is no region.
    assert!(apply(&d, &set_loop(vec![audible], LoopCount::Count(2))).is_err());
}

#[test]
fn a_fill_loop_repeats_until_the_next_region() {
    let (d, region, ..) = fixture();
    let (d, ids) = insert(
        &d,
        L0,
        vec![EventSpec::new(
            Tick(3 * BAR + 2 * Q),
            EventBody::midi_region(Tick(BAR)),
        )],
    );
    let next = ids[0];
    let d = run(&d, set_loop(vec![region], LoopCount::Fill)).doc;
    assert_eq!(loop_of(&d, region), LoopCount::Fill);
    assert_eq!(loop_of(&d, next), LoopCount::Count(1));
    assert_eq!(
        played(&d),
        vec![
            (Q, 36, Q),
            (BAR + Q, 36, Q),
            (2 * BAR + Q, 36, Q),
            (3 * BAR + Q, 36, Q)
        ]
    );
}

#[test]
fn loop_on_an_audio_region_is_refused() {
    let (d, audio, midi) = mixed();
    assert_eq!(LOOP_MIDI_ONLY, "Loop works on MIDI regions");
    for regions in [vec![audio], vec![midi, audio]] {
        let mut h = History::new(d.clone());
        match h.execute(
            &set_loop(regions.clone(), LoopCount::Count(2)),
            &ViewFilter::default(),
        ) {
            Err(ModelError::Invalid { reason }) => assert_eq!(reason, LOOP_MIDI_ONLY),
            other => panic!("{regions:?}: expected the refusal, got {other:?}"),
        }
        assert_eq!(h.doc(), &d, "nothing changes");
        assert_eq!(h.undo_depth(), 0);
    }
}

#[test]
fn trimming_a_looped_region_keeps_its_loop() {
    let (d, region, ..) = fixture();
    let d = run(&d, set_loop(vec![region], LoopCount::Count(2))).doc;
    let d = run(&d, trim(region, 0, 2 * Q)).doc;
    assert_eq!(loop_of(&d, region), LoopCount::Count(2));
    assert_eq!(played(&d), vec![(Q, 36, Q), (3 * Q, 36, Q)]);
}

fn ghosts(d: &Document, region: EventId) -> Vec<(i64, i64)> {
    loop_ghosts(d, region)
        .unwrap()
        .into_iter()
        .map(|(a, b)| (a.0, b.0))
        .collect()
}

#[test]
fn loop_ghosts_stop_at_the_next_region() {
    let (d, region, audible, ..) = fixture();
    assert!(ghosts(&d, region).is_empty(), "a region that plays once");
    let d2 = run(&d, set_loop(vec![region], LoopCount::Count(3))).doc;
    assert_eq!(
        ghosts(&d2, region),
        [(BAR, 2 * BAR), (2 * BAR, 3 * BAR)],
        "each repeat's span"
    );
    // Fill: up to the next region's start, the last repeat cut there.
    let (d3, ids) = insert(
        &d,
        L0,
        vec![EventSpec::new(
            Tick(3 * BAR + 2 * Q),
            EventBody::midi_region(Tick(BAR)),
        )],
    );
    let next = ids[0];
    let d3 = run(&d3, set_loop(vec![region], LoopCount::Fill)).doc;
    assert_eq!(
        ghosts(&d3, region),
        [
            (BAR, 2 * BAR),
            (2 * BAR, 3 * BAR),
            (3 * BAR, 3 * BAR + 2 * Q)
        ]
    );
    assert!(ghosts(&d3, next).is_empty());
    // With no next region: the lane's own length (ruling R15).
    let d4 = run(&d, set_loop(vec![region], LoopCount::Fill)).doc;
    assert!(
        ghosts(&d4, region).is_empty(),
        "a one-bar song: the region itself never lengthens it"
    );
    let d5 = run(
        &d4,
        Command::Lane(LaneCmd::SetLength {
            seq: S,
            lane: L0,
            length: Some(Tick(2 * BAR + Q)),
            looped: false,
            locked: false,
        }),
    )
    .doc;
    assert_eq!(
        ghosts(&d5, region),
        [(BAR, 2 * BAR), (2 * BAR, 2 * BAR + Q)]
    );
    // Else the sequence's end, from the other events: a note on another
    // track ending in bar 4 makes it four bars.
    let (d6, other) = add_lane(&d4, "Other");
    let (d6, _) = insert(&d6, other, vec![note(3 * BAR, 40)]);
    assert_eq!(
        ghosts(&d6, region),
        [(BAR, 2 * BAR), (2 * BAR, 3 * BAR), (3 * BAR, 4 * BAR)]
    );
    // Only a MIDI region has ghosts.
    assert!(loop_ghosts(&d6, audible).unwrap().is_empty());
}

/// Task 18 fix round 1 (the R15 ruling): a Fill loop's end never comes
/// from the region itself. Alone on an empty song it has none, so it
/// plays its first pass only; with other events ending at or before its
/// first pass's end, too.
#[test]
fn a_fill_region_alone_on_an_empty_song_plays_once() {
    let (d, ids) = insert(
        &song(),
        L0,
        vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(Q)))],
    );
    let region = ids[0];
    let (d, _) = insert(&d, L0, vec![note(0, 60)]);
    let d = run(&d, set_loop(vec![region], LoopCount::Fill)).doc;
    assert_eq!(played(&d), vec![(0, 60, Q)]);
    assert!(ghosts(&d, region).is_empty());
    assert_eq!(
        core_model::query::seq_length(&d, S).unwrap(),
        Tick(BAR),
        "the song is as long as before"
    );
    // A region whose first pass ends mid-bar after everything else: the
    // others end at bar 1, so no repeat up to its own bar line.
    let (d2, other) = add_lane(&song(), "Other");
    let (d2, _) = insert(&d2, other, vec![note(0, 40)]);
    let (d2, ids) = insert(
        &d2,
        L0,
        vec![EventSpec::new(
            Tick(BAR - Q),
            EventBody::midi_region(Tick(2 * Q)),
        )],
    );
    let r2 = ids[0];
    let (d2, _) = insert(&d2, L0, vec![note(BAR - Q, 60)]);
    let d2 = run(&d2, set_loop(vec![r2], LoopCount::Fill)).doc;
    assert!(ghosts(&d2, r2).is_empty());
    assert_eq!(
        played(&d2)
            .into_iter()
            .filter(|n| n.1 == 60)
            .collect::<Vec<_>>(),
        vec![(BAR - Q, 60, Q)]
    );
}

fn join(regions: Vec<EventId>) -> Command {
    Command::Region(RegionCmd::Join { regions })
}

/// A MIDI region spec `[tick, tick + length)` named `name`, its fill cap
/// `cap`.
fn named_region(tick: i64, length: i64, name: &str, cap: Option<i64>) -> EventSpec {
    EventSpec::new(
        Tick(tick),
        EventBody::MidiRegion {
            length: Tick(length),
            name: Some(name.into()),
            loop_count: LoopCount::Count(1),
            fill_cap: cap.map(Tick),
            pattern: None,
        },
    )
}

/// Lane 0 holds "A" `[0, BAR)` (a fill cap of its whole bar) owning a note at `Q`
/// and a two-beat note at `BAR - Q` that its end cuts, and "B" `[2 * BAR,
/// 3 * BAR)` owning a note at `2 * BAR + Q` and a hidden one past its end
/// at `3 * BAR + Q`. Returns `(doc, a, b, [a1, a2, b1, b_hidden])`.
fn two_regions() -> (Document, EventId, EventId, [EventId; 4]) {
    let (d, ids) = insert(
        &song(),
        L0,
        vec![
            named_region(0, BAR, "A", None),
            named_region(2 * BAR, BAR, "B", None),
        ],
    );
    let (a, b) = (ids[0], ids[1]);
    // Placed as they are: an insert would grow A over the long note.
    let long = EventSpec::new(Tick(BAR - Q), EventBody::note(62, 0x8000, Tick(2 * Q)));
    let (d, a1) = place_owned(&d, note(Q, 60), a);
    let (d, a2) = place_owned(&d, long, a);
    let (d, b1) = place_owned(&d, note(2 * BAR + Q, 64), b);
    let (d, hidden) = place_owned(&d, note(3 * BAR + Q, 67), b);
    let notes = [a1, a2, b1];
    let d = capped(&d, a, BAR);
    assert!(
        matches!(
            ev(&d, a).body,
            EventBody::MidiRegion {
                fill_cap: Some(_),
                ..
            }
        ),
        "A is capped"
    );
    (d, a, b, [notes[0], notes[1], notes[2], hidden])
}

/// `d` with lane 0's region `id` given a fill cap of `cap` (as a Replace
/// over a Fill loop's passes leaves one; no command sets it).
fn capped(d: &Document, id: EventId, cap: i64) -> Document {
    let mut repr = DocumentRepr::from(d.clone());
    for take in repr.sequences[0].lanes[0].takes.iter_mut() {
        let Some(mut e) = take.events.values().find(|e| e.id == id).cloned() else {
            continue;
        };
        if let EventBody::MidiRegion { fill_cap, .. } = &mut e.body {
            *fill_cap = Some(Tick(cap));
        }
        take.events.insert(e.key(), e);
    }
    Document::from_parts(repr).unwrap()
}

#[test]
fn join_spans_and_takes_all_events() {
    let (d, a, b, [a1, a2, b1, hidden]) = two_regions();
    // Another track's Fill loop takes its end from the song's end.
    let (d, other) = add_lane(&d, "Other");
    let (d, ids) = insert(
        &d,
        other,
        vec![EventSpec::new(Tick(0), EventBody::midi_region(Tick(Q)))],
    );
    let fill = ids[0];
    let (d, _) = insert(&d, other, vec![note(0, 40)]);
    let d = run(&d, set_loop(vec![fill], LoopCount::Fill)).doc;
    let ghosts_before = ghosts(&d, fill);
    assert!(!ghosts_before.is_empty());
    let played_before = played(&d);
    assert!(
        played_before.contains(&(BAR - Q, 62, Q)),
        "A's end cuts the long note: {played_before:?}"
    );

    assert_eq!(join(vec![a, b]).name(), "Join Regions");
    let mut h = History::new(d.clone());
    // The later region first: the earliest is still the one kept.
    let report = h
        .execute(&join(vec![b, a]), &ViewFilter::default())
        .unwrap();
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(h.undo_label(), Some("Join Regions"));
    assert_eq!(report.removed, vec![AnyId::Event(b)]);
    assert!(report.created.is_empty(), "{report:?}");
    assert!(report.warnings.is_empty(), "nothing hidden came back");
    let after = h.doc().clone();
    assert!(after.event(b).is_err(), "B is gone");
    let r = ev(&after, a);
    assert_eq!(r.tick, Tick(0));
    assert!(!r.mute);
    assert_eq!(
        r.body,
        EventBody::MidiRegion {
            length: Tick(3 * BAR),
            name: Some("A".into()),
            loop_count: LoopCount::Count(1),
            fill_cap: None,
            pattern: None,
        },
        "the earliest start to the latest end, A's name, no fill cap"
    );
    for id in [a1, a2, b1, hidden] {
        assert_eq!(ev(&after, id).region, Some(a), "{id:?} moves to A");
        assert_eq!(ev(&after, id).tick, ev(&d, id).tick, "{id:?} stays put");
    }
    assert_eq!(
        duration_of(&after, a2),
        Tick(Q),
        "the note A's end cut keeps its cut"
    );
    assert_eq!(played(&after), played_before, "the song plays as before");
    assert_eq!(ghosts(&after, fill), ghosts_before, "no other loop changes");
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
    h.redo().unwrap();
    assert_eq!(h.doc(), &after);
}

#[test]
fn join_reports_hidden_notes_brought_back() {
    let (d, a, b, [.., hidden]) = two_regions();
    // A hides a note past its end (inside the joined span) and B one
    // before its start; B's note past the span stays hidden.
    let (d, h1) = place_owned(&d, note(BAR + Q, 70), a);
    let (d, h2) = place_owned(&d, note(2 * BAR - Q, 71), b);
    let before = played(&d);
    let applied = run(&d, join(vec![a, b]));
    assert_eq!(
        applied.report.warnings,
        vec!["Join brought back 2 hidden notes".to_owned()]
    );
    let after = played(&applied.doc);
    let mut want = before.clone();
    want.extend([(BAR + Q, 70, Q), (2 * BAR - Q, 71, Q)]);
    want.sort();
    assert_eq!(after, want);
    for id in [h1, h2, hidden] {
        assert_eq!(ev(&applied.doc, id).region, Some(a));
    }
    // One hidden note says it in the singular.
    let (d1, a1, b1, _) = two_regions();
    let (d1, _) = place_owned(&d1, note(BAR + Q, 70), a1);
    assert_eq!(
        run(&d1, join(vec![a1, b1])).report.warnings,
        vec!["Join brought back 1 hidden note".to_owned()]
    );
}

#[test]
fn join_refuses_looped_regions_other_tracks_and_audio_with_words() {
    assert_eq!(JOIN_NEEDS_TWO, "Select two or more regions to join");
    assert_eq!(UNLOOP_TO_JOIN, "Unloop the regions to join them");
    assert_eq!(JOIN_ONE_TRACK, "Join regions on one track");
    assert_eq!(JOIN_MIDI_ONLY, "Join works on MIDI regions");
    let (d, a, b, [a1, ..]) = two_regions();
    let refused = |d: &Document, regions: Vec<EventId>, words: &str| {
        let mut h = History::new(d.clone());
        match h.execute(&join(regions.clone()), &ViewFilter::default()) {
            Err(ModelError::Invalid { reason }) => assert_eq!(reason, words, "{regions:?}"),
            other => panic!("{regions:?}: expected {words:?}, got {other:?}"),
        }
        assert_eq!(h.doc(), d, "nothing changes");
        assert_eq!(h.undo_depth(), 0);
    };
    // Fewer than two regions.
    refused(&d, vec![], JOIN_NEEDS_TWO);
    refused(&d, vec![a], JOIN_NEEDS_TWO);
    refused(&d, vec![a, a], JOIN_NEEDS_TWO);
    // A note is no region.
    assert!(apply(&d, &join(vec![a, a1])).is_err());
    // A looped region, either kind of loop.
    for count in [LoopCount::Count(2), LoopCount::Fill] {
        let looped = run(&d, set_loop(vec![b], count)).doc;
        refused(&looped, vec![a, b], UNLOOP_TO_JOIN);
    }
    // Another track.
    let (d2, other) = add_lane(&d, "Other");
    let (d2, ids) = insert(
        &d2,
        other,
        vec![EventSpec::new(Tick(BAR), EventBody::midi_region(Tick(BAR)))],
    );
    refused(&d2, vec![a, ids[0]], JOIN_ONE_TRACK);
    // Another take of the same track (ruling R16).
    let d3 = run(
        &d,
        Command::Lane(LaneCmd::AddTake {
            seq: S,
            lane: L0,
            name: "Take 2".into(),
        }),
    )
    .doc;
    let (d3, ids) = insert(
        &d3,
        L0,
        vec![EventSpec::new(
            Tick(4 * BAR),
            EventBody::midi_region(Tick(BAR)),
        )],
    );
    assert_ne!(d3.locate(ids[0]).unwrap().take, d3.locate(a).unwrap().take);
    refused(&d3, vec![a, ids[0]], JOIN_ONE_TRACK);
    // Audio regions, with a MIDI one or alone.
    let (d4, audio, midi) = mixed();
    refused(&d4, vec![midi, audio], JOIN_MIDI_ONLY);
    let d5 = run(&d4, split(vec![audio], BAR)).doc;
    let parts: Vec<EventId> = regions_on(&d5, L0).into_iter().map(|r| r.1).collect();
    assert_eq!(parts.len(), 2);
    refused(&d5, parts, JOIN_MIDI_ONLY);
}

#[test]
fn unselected_regions_between_are_untouched() {
    let (d, a, b, _) = two_regions();
    let (d, ids) = insert(&d, L0, vec![named_region(BAR + 2 * Q, Q, "Between", None)]);
    let between = ids[0];
    let (d, notes) = insert(&d, L0, vec![note(BAR + 2 * Q, 72)]);
    assert_eq!(ev(&d, notes[0]).region, Some(between));
    let before = played(&d);
    let after = run(&d, join(vec![a, b])).doc;
    assert_eq!(
        ev(&after, between),
        ev(&d, between),
        "the region in between"
    );
    assert_eq!(ev(&after, notes[0]), ev(&d, notes[0]), "and its note");
    assert_eq!(window(&ev(&after, a)), Some((Tick(0), Tick(3 * BAR))));
    assert_eq!(played(&after), before);
}

/// Fix round 1 (I-1): `d` with the regions `ids` muted or unmuted.
fn muted(d: &Document, ids: Vec<EventId>, mute: bool) -> Document {
    run(d, Command::Event(EventCmd::SetMute { events: ids, mute })).doc
}

/// Applies `c` through History: the refusal's words, and nothing changed.
fn refused_unchanged(d: &Document, c: Command, words: &str) {
    let mut h = History::new(d.clone());
    match h.execute(&c, &ViewFilter::default()) {
        Err(ModelError::Invalid { reason }) => assert_eq!(reason, words, "{c:?}"),
        other => panic!("{c:?}: expected {words:?}, got {other:?}"),
    }
    assert_eq!(h.doc(), d, "nothing changes");
    assert_eq!(h.undo_depth(), 0);
}

#[test]
fn a_mixed_mute_join_is_refused_and_changes_nothing() {
    assert_eq!(JOIN_SAME_MUTE, "Mute or unmute them all to join");
    let (d, a, b, _) = two_regions();
    refused_unchanged(&muted(&d, vec![b], true), join(vec![a, b]), JOIN_SAME_MUTE);
    refused_unchanged(&muted(&d, vec![a], true), join(vec![a, b]), JOIN_SAME_MUTE);
}

#[test]
fn an_all_muted_join_keeps_everything_muted() {
    let (d, a, b, notes) = two_regions();
    let d = muted(&d, vec![a, b], true);
    assert_eq!(played(&d), vec![], "both muted");
    let after = run(&d, join(vec![a, b])).doc;
    assert!(ev(&after, a).mute, "the joined region stays muted");
    assert_eq!(played(&after), vec![], "still silent");
    for id in notes {
        assert_eq!(ev(&after, id).region, Some(a));
    }
}

/// Fix round 1 (I-2): an unselected looped region starting at `tick`
/// on lane 0 between A and B, looped `count`.
fn looped_between(count: LoopCount) -> (Document, EventId, EventId, EventId) {
    let (d, a, b, _) = two_regions();
    let (d, ids) = insert(
        &d,
        L0,
        vec![EventSpec::new(
            Tick(BAR + Q),
            EventBody::midi_region(Tick(Q)),
        )],
    );
    let between = ids[0];
    let d = run(&d, set_loop(vec![between], count)).doc;
    (d, a, b, between)
}

#[test]
fn a_fill_loop_in_between_is_refused() {
    assert_eq!(
        UNLOOP_BETWEEN_TO_JOIN,
        "Unloop the region in between to join"
    );
    let (d, a, b, _) = looped_between(LoopCount::Fill);
    refused_unchanged(&d, join(vec![a, b]), UNLOOP_BETWEEN_TO_JOIN);
}

#[test]
fn a_count_loop_in_between_is_refused() {
    let (d, a, b, between) = looped_between(LoopCount::Count(2));
    refused_unchanged(&d, join(vec![a, b]), UNLOOP_BETWEEN_TO_JOIN);
    // Unlooped, the join goes through and leaves it alone.
    let d = run(&d, set_loop(vec![between], LoopCount::Count(1))).doc;
    let after = run(&d, join(vec![a, b])).doc;
    assert_eq!(ev(&after, between), ev(&d, between));
}
