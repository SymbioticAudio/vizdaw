//! Region commands (MIDI regions plan Task 5 onward): a region moves and
//! copies with every event it owns, hidden ones included; automation
//! never moves with it.

use core_model::automation::AutomationTarget;
use core_model::command::{Command, DrumCmd, EventCmd, LaneCmd, RegionCmd, SequenceCmd, apply};
use core_model::document::{Document, DocumentRepr};
use core_model::error::ModelError;
use core_model::event::{Event, EventBody, EventSpec};
use core_model::history::History;
use core_model::ids::{AnyId, EventId, LaneId, SeqId, StripId};
use core_model::lane::{InputChannels, LaneInput};
use core_model::midi_region::window;
use core_model::placement::MIDI_ON_AUDIO;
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
    let mut repr = DocumentRepr::from(d.clone());
    let id = EventId(repr.counters.event);
    repr.counters.event += 1;
    let lane = &mut repr.sequences[0].lanes[0];
    let active = lane.active_take;
    let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
    let mut e = spec.with_id(id);
    e.region = Some(owner);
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
