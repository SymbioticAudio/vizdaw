//! Where each track plays (`Session::track_plays`), and the snapshot's
//! word that a track is hidden: what the mixer hides channels by.

use core_engine::fixtures::{Builder, Q};
use core_model::command::{Command, DrumCmd, LaneCmd};
use core_model::event::{EventBody, EventSpec, Fade, LoopCount};
use core_model::ids::{DestId, LaneId, SeqId, StepRowId};
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::time::Tick;
use std::sync::Arc;
use vizdaw_ffi::Session;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit};

/// Destinations A, B and C, and a track on A in sequence "S".
struct Song {
    b: Builder,
    seq: SeqId,
    lane: LaneId,
    dests: [DestId; 3],
}

fn song() -> Song {
    let mut b = Builder::new();
    let mut dest = |name: &str| b.dest(name, &format!("{name} Port"), 0).unwrap();
    let dests = [dest("A"), dest("B"), dest("C")];
    let (seq, lane) = b.sequence("S", "Keys", Some(dests[0])).unwrap();
    Song {
        b,
        seq,
        lane,
        dests,
    }
}

fn open(b: Builder) -> Arc<Session> {
    Session::from_document(b.finish()).unwrap()
}

/// What track `lane` plays: its paths, and its destinations.
fn plays(s: &Session, lane: LaneId) -> (Vec<u64>, Vec<u64>) {
    let rows = s.track_plays().unwrap();
    let row = rows.into_iter().find(|r| r.lane == lane.0).unwrap();
    (row.paths, row.dests)
}

fn note(tick: i64, dest: Option<DestId>) -> EventSpec {
    EventSpec {
        dest,
        ..EventSpec::new(Tick(tick), EventBody::note(60, 100, Tick(Q)))
    }
}

#[test]
fn a_track_plays_its_own_destination() {
    let x = song();
    let s = open(x.b);
    assert_eq!(plays(&s, x.lane), (vec![], vec![x.dests[0].0]));
}

#[test]
fn a_track_plays_what_its_notes_and_other_events_name() {
    let mut x = song();
    let cc = EventSpec {
        dest: Some(x.dests[2]),
        ..EventSpec::new(Tick(0), EventBody::Cc { index: 1, value: 0 })
    };
    let notes = vec![note(0, None), note(Q, Some(x.dests[1])), cc];
    x.b.events(x.seq, x.lane, notes).unwrap();
    let s = open(x.b);
    let all: Vec<u64> = x.dests.iter().map(|d| d.0).collect();
    assert_eq!(plays(&s, x.lane), (vec![], all));
}

#[test]
fn a_track_plays_what_its_drum_rows_name() {
    let mut x = song();
    x.b.drum_rows(x.seq, x.lane, &[("Kick", 36)]).unwrap();
    let row = DrumCmd::AddRow {
        seq: x.seq,
        lane: x.lane,
        name: "Snare".into(),
        note: 38,
        dest: Some(x.dests[1]),
    };
    x.b.run(Command::Drum(row)).unwrap();
    let s = open(x.b);
    assert_eq!(
        plays(&s, x.lane),
        (vec![], vec![x.dests[0].0, x.dests[1].0]),
        "with no hit yet"
    );
}

#[test]
fn a_track_plays_what_its_pattern_rows_name() {
    let mut x = song();
    let row = StepRow {
        id: StepRowId(1),
        name: "Kick".into(),
        note: 36,
        dest: Some(x.dests[2]),
        mute: false,
        size: StepSize::Quarter,
        hit_len: 50,
        steps: vec![Step {
            velocity: NEW_HIT,
            repeats: 1,
        }],
    };
    let body = EventBody::MidiRegion {
        length: Tick(4 * Q),
        name: None,
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: Some(Arc::new(StepPattern {
            phase: Tick(0),
            swing: 50,
            rows: vec![row],
        })),
    };
    x.b.event(x.seq, x.lane, 0, body).unwrap();
    let s = open(x.b);
    assert_eq!(
        plays(&s, x.lane),
        (vec![], vec![x.dests[0].0, x.dests[2].0])
    );
}

/// An audio track plays its path. Its own destination counts only while
/// something on it goes there.
#[test]
fn a_track_with_audio_regions_plays_its_output() {
    let mut x = song();
    let media = x.b.media("Media/a.caf", 48_000, 2).unwrap();
    let audio = x.b.lane(x.seq, "Vox", None).unwrap();
    let fade = Fade::default;
    x.b.region(x.seq, audio, 0, media, 0, 4_800, 0.0, fade(), fade())
        .unwrap();
    let out = x.b.doc().lane(x.seq, audio).unwrap().audio_out;
    assert!(out.is_some());
    x.b.run(Command::Lane(LaneCmd::SetOutput {
        seq: x.seq,
        lane: x.lane,
        output: out,
    }))
    .unwrap();
    let s = open(x.b);
    let out: Vec<u64> = out.iter().map(|o| o.0).collect();
    assert_eq!(plays(&s, audio), (out.clone(), vec![]));
    assert_eq!(plays(&s, x.lane), (out, vec![]), "nothing goes to A");
}

/// Only what plays counts: another take's notes do not.
#[test]
fn another_takes_notes_do_not_count() {
    let mut x = song();
    x.b.events(x.seq, x.lane, vec![note(0, Some(x.dests[1]))])
        .unwrap();
    x.b.run(Command::Lane(LaneCmd::AddTake {
        seq: x.seq,
        lane: x.lane,
        name: "Take 2".into(),
    }))
    .unwrap();
    let takes = &x.b.doc().lane(x.seq, x.lane).unwrap().takes;
    let (first, second) = (takes[0].id, takes[1].id);
    let mut pick = |take| {
        x.b.run(Command::Lane(LaneCmd::SetActiveTake {
            seq: x.seq,
            lane: x.lane,
            take,
        }))
        .unwrap();
        plays(&Session::from_document(x.b.doc().clone()).unwrap(), x.lane).1
    };
    assert_eq!(pick(second), [x.dests[0].0]);
    assert_eq!(pick(first), [x.dests[0].0, x.dests[1].0]);
}

/// Every sequence's tracks, each as it is after edits, Undo and Redo.
#[test]
fn the_rows_follow_every_edit() {
    let mut x = song();
    let ids = x.b.events(x.seq, x.lane, vec![note(0, None)]).unwrap();
    let (other, far) = x.b.sequence("T", "Far", Some(x.dests[2])).unwrap();
    let s = open(x.b);
    let rows = s.track_plays().unwrap();
    let at: Vec<(u64, u64, bool)> = rows.iter().map(|r| (r.seq, r.lane, r.hidden)).collect();
    assert_eq!(at, [(x.seq.0, x.lane.0, false), (other.0, far.0, false)]);
    assert!(!s.snapshot().unwrap().hidden_tracks);

    let to_b = EventEdit::SetDest {
        events: vec![ids[0].0],
        dest: Some(x.dests[1].0),
    };
    s.edit(EditCommand::Event { edit: to_b }, None).unwrap();
    let both = vec![x.dests[0].0, x.dests[1].0];
    assert_eq!(plays(&s, x.lane).1, both);
    s.undo().unwrap();
    assert_eq!(plays(&s, x.lane).1, [x.dests[0].0]);
    s.redo().unwrap();
    assert_eq!(plays(&s, x.lane).1, both);

    let hide = |hidden| EditCommand::Lane {
        edit: LaneEdit::SetHidden {
            seq: other.0,
            lanes: vec![far.0],
            hidden,
        },
    };
    assert!(s.edit(hide(true), None).unwrap().hidden_tracks);
    let hidden = |s: &Session| -> Vec<bool> {
        let rows = s.track_plays().unwrap();
        rows.iter().map(|r| r.hidden).collect()
    };
    assert_eq!(hidden(&s), [false, true]);
    assert!(!s.undo().unwrap().hidden_tracks);
    assert_eq!(hidden(&s), [false, false]);
    s.close().unwrap();
}

/// Sequence "S" (Keys, on A) in "Main", where the track Song holds only a
/// reference to it, and Main in "Outer" the same way.
struct Nested {
    x: Song,
    main: (SeqId, LaneId),
    outer: (SeqId, LaneId),
    /// The reference to "S".
    inner_ref: u64,
}

fn nested() -> Nested {
    let mut x = song();
    x.b.events(x.seq, x.lane, vec![note(0, None)]).unwrap();
    let main = x.b.sequence("Main", "Song", None).unwrap();
    let outer = x.b.sequence("Outer", "All", None).unwrap();
    let inner_ref = x.b.reference(main.0, main.1, 0, x.seq, 1, 0).unwrap().0;
    x.b.reference(outer.0, outer.1, 0, main.0, 1, 0).unwrap();
    Nested {
        x,
        main,
        outer,
        inner_ref,
    }
}

/// A reference plays every track of its sequence, hidden and muted ones
/// too, and what the references there play. A change there is seen,
/// though the track with the reference did not change.
#[test]
fn a_track_plays_what_the_sequences_it_references_play() {
    let n = nested();
    let (seq, keys, [a, b, _]) = (n.x.seq, n.x.lane, n.x.dests);
    let s = open(n.x.b);
    let both = |s: &Session| (plays(s, n.main.1).1, plays(s, n.outer.1).1);
    assert_eq!(both(&s), (vec![a.0], vec![a.0]));
    let lane = |edit| s.edit(EditCommand::Lane { edit }, None).unwrap();
    lane(LaneEdit::SetHidden {
        seq: seq.0,
        lanes: vec![keys.0],
        hidden: true,
    });
    assert_eq!(both(&s), (vec![a.0], vec![a.0]), "a hidden track plays");
    for lanes in [(seq, keys), n.main] {
        lane(LaneEdit::SetFlags {
            seq: lanes.0.0,
            lane: lanes.1.0,
            mute: Some(true),
            solo: None,
            arm: None,
        });
    }
    assert_eq!(both(&s), (vec![a.0], vec![a.0]), "muted tracks count");
    lane(LaneEdit::SetDest {
        seq: seq.0,
        lane: keys.0,
        dest: Some(b.0),
    });
    assert_eq!(both(&s), (vec![b.0], vec![b.0]));
    let gone = EventEdit::Delete {
        events: vec![n.inner_ref],
    };
    s.edit(EditCommand::Event { edit: gone }, None).unwrap();
    assert_eq!(both(&s), (vec![], vec![]), "the reference is deleted");
    s.undo().unwrap();
    assert_eq!(both(&s), (vec![b.0], vec![b.0]));
    s.close().unwrap();
}

/// The outputs of the audio tracks there count as well.
#[test]
fn a_track_plays_the_outputs_of_the_sequences_it_references() {
    let mut n = nested();
    let media = n.x.b.media("Media/a.caf", 48_000, 2).unwrap();
    let audio = n.x.b.lane(n.x.seq, "Vox", None).unwrap();
    let fade = Fade::default;
    n.x.b
        .region(n.x.seq, audio, 0, media, 0, 4_800, 0.0, fade(), fade())
        .unwrap();
    let out = n.x.b.doc().lane(n.x.seq, audio).unwrap().audio_out.unwrap();
    let a = n.x.dests[0].0;
    let s = open(n.x.b);
    assert_eq!(plays(&s, n.main.1), (vec![out.0], vec![a]));
    assert_eq!(plays(&s, n.outer.1), (vec![out.0], vec![a]));
    s.close().unwrap();
}
