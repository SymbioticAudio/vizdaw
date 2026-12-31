//! Patterns through the app's rows (step sequencer plan Task 5): a pattern
//! goes out and comes back equal, a list edit and a copy keep it, and the
//! hits the app reads are the ones that play.

use core_engine::fixtures::{Builder, Q};
use core_model::command::{Command, EventCmd, LaneCmd};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::ids::{DestId, LaneId, SeqId, StepRowId};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::query::flatten;
use core_model::selection::ViewFilter;
use core_model::time::Tick;
use std::sync::Arc;
use vizdaw_ffi::edit::PasteTrackRow;
use vizdaw_ffi::events::spec;
use vizdaw_ffi::pattern::{PatternEdit, StepCell, StepSizeRow, StepValueRow};
use vizdaw_ffi::{
    EditCommand, EventEdit, EventKindRow, EventRow, PatternHitRow, RegionEdit, Session,
};

const BAR: i64 = 4 * Q;

/// Row `id` on note `note`, its second step off and its third a roll.
fn row(id: u64, note: u8, size: StepSize, dest: Option<DestId>) -> StepRow {
    let step = |velocity, repeats| Step { velocity, repeats };
    StepRow {
        id: StepRowId(id),
        name: format!("Row {id}"),
        note,
        dest,
        mute: false,
        size,
        hit_len: 40,
        steps: vec![step(50_000, 1), step(0, 1), step(20_000, 3)],
    }
}

struct Song {
    doc: Document,
    seq: SeqId,
    lane: LaneId,
    region: u64,
}

/// A track with a two-bar pattern at bar 2: swung sixteenths, a triplet
/// row on a destination of its own, and a muted row.
fn song() -> Song {
    let mut b = Builder::new();
    let keys = b.dest("Keys", "builtin:synth", 0).unwrap();
    let drums = b.dest("Drums", "builtin:synth", 1).unwrap();
    let (seq, lane) = b.sequence("S", "L", Some(keys)).unwrap();
    let mut muted = row(9, 42, StepSize::Eighth, None);
    muted.mute = true;
    let pattern = StepPattern {
        phase: Tick(Q / 4),
        swing: 62,
        rows: vec![
            row(3, 36, StepSize::Sixteenth, None),
            row(4, 38, StepSize::EighthT, Some(drums)),
            muted,
        ],
    };
    let body = EventBody::MidiRegion {
        length: Tick(2 * BAR),
        name: Some("Beat".into()),
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: Some(Arc::new(pattern)),
    };
    let region = b.event(seq, lane, BAR, body).unwrap().0;
    Song {
        doc: b.finish(),
        seq,
        lane,
        region,
    }
}

/// What plays: tick, length, pitch and velocity.
type Notes = Vec<(i64, i64, u8, u16)>;

fn played(doc: &Document, seq: SeqId) -> Notes {
    let mut out: Notes = flatten(doc, seq, None, &ViewFilter::default())
        .unwrap()
        .filter_map(|e| match e.body {
            EventBody::Note {
                pitch,
                velocity,
                duration,
                ..
            } => Some((e.tick.0, duration.0, pitch, velocity)),
            _ => None,
        })
        .collect();
    out.sort_unstable();
    out
}

struct Open {
    s: Arc<Session>,
    seq: u64,
    lane: u64,
    region: u64,
}

fn open() -> Open {
    let a = song();
    Open {
        s: Session::from_document(a.doc).unwrap(),
        seq: a.seq.0,
        lane: a.lane.0,
        region: a.region,
    }
}

impl Open {
    fn edit(&self, edit: EventEdit) {
        self.s.edit(EditCommand::Event { edit }, None).unwrap();
    }

    fn regions(&self) -> Vec<EventRow> {
        let rows = self.s.lane_events(self.seq, self.lane).unwrap().events;
        let regions = rows.into_iter();
        regions
            .filter(|r| r.kind == EventKindRow::MidiRegion)
            .collect()
    }

    fn row(&self) -> EventRow {
        let mut all = self.regions().into_iter();
        all.find(|r| r.id == self.region).unwrap()
    }

    /// The hits of region `region`, from its start: row, step, tick,
    /// length, velocity.
    fn hits(&self, region: &EventRow) -> Vec<(u64, u32, i64, i64, u16)> {
        let all = self.s.pattern_hits(self.seq, self.lane).unwrap();
        all.iter()
            .filter(|h| h.region == region.id)
            .map(|h| (h.row, h.step, h.tick - region.tick, h.length, h.velocity))
            .collect()
    }
}

#[test]
fn a_pattern_goes_out_and_comes_back_equal() {
    let a = song();
    let s = Session::from_document(a.doc.clone()).unwrap();
    let rows = s.lane_events(a.seq.0, a.lane.0).unwrap().events;
    let row = rows.iter().find(|r| r.id == a.region).unwrap();
    let shown = row.pattern.as_ref().unwrap();
    assert_eq!((shown.phase, shown.swing), (Q / 4, 62));
    assert_eq!(shown.rows[1].name, "Row 4");
    assert_eq!(s.pattern(a.region).unwrap().as_ref(), Some(shown));
    let stored = a.doc.event(core_model::ids::EventId(a.region)).unwrap().0;
    assert_eq!(spec(row).unwrap(), stored.spec());

    // Every step size.
    let mut row = row.clone();
    for size in StepSize::ALL {
        let p = row.pattern.as_mut().unwrap();
        p.rows[0].size = size.into();
        let EventBody::MidiRegion { pattern, .. } = spec(&row).unwrap().body else {
            panic!("a region");
        };
        assert_eq!(pattern.unwrap().rows[0].size, size);
    }
}

#[test]
fn only_a_region_with_a_pattern_has_one() {
    let a = open();
    a.edit(EventEdit::Insert {
        seq: a.seq,
        lane: a.lane,
        events: vec![EventRow {
            duration: BAR,
            ref_loops: 1,
            ..EventRow::blank(0, 8 * BAR, EventKindRow::MidiRegion)
        }],
    });
    let plain = a.regions().into_iter().find(|r| r.id != a.region).unwrap();
    assert_eq!(plain.pattern, None);
    assert_eq!(a.s.pattern(plain.id).unwrap(), None);
    assert!(a.s.pattern(999_999).is_err());
}

#[test]
fn an_edit_from_the_list_keeps_the_pattern() {
    let a = open();
    let before = a.row();
    let hits = a.hits(&before);
    a.edit(EventEdit::Replace {
        event: a.region,
        row: EventRow {
            region_name: Some("Fill".into()),
            tick: 0,
            pattern: None,
            ..before.clone()
        },
    });
    let now = a.row();
    assert_eq!((now.region_name.as_deref(), now.tick), (Some("Fill"), 0));
    assert_eq!(now.pattern, before.pattern);
    assert_eq!(a.hits(&now), hits);
    a.s.undo().unwrap();
    assert_eq!(a.row(), before);

    // With a pattern, it takes that one.
    let mut row = before.clone();
    row.pattern.as_mut().unwrap().swing = 50;
    a.edit(EventEdit::Replace {
        event: a.region,
        row: row.clone(),
    });
    assert_eq!(a.row(), row);
}

/// Mute, loop and length, each alone, from a row without the pattern: only
/// that changes.
#[test]
fn one_field_edited_from_the_list_changes_nothing_else() {
    let a = open();
    let before = a.row();
    let hits = a.hits(&before);
    let edits: [fn(&mut EventRow); 3] = [
        |r| r.mute = true,
        |r| r.ref_loops = 3,
        |r| r.duration = 4 * BAR,
    ];
    for change in edits {
        let mut want = before.clone();
        change(&mut want);
        assert_ne!(want, before);
        let row = EventRow {
            pattern: None,
            ..want.clone()
        };
        a.edit(EventEdit::Replace {
            event: a.region,
            row,
        });
        assert_eq!(a.row(), want);
        let now = a.hits(&want);
        if want.duration == before.duration {
            assert_eq!(now, hits);
        } else {
            // The same hits, and more after them.
            assert!(now.len() > hits.len());
            let places = |h: &[(u64, u32, i64, i64, u16)]| -> Vec<(u64, u32, i64)> {
                h.iter().map(|h| (h.0, h.1, h.2)).collect()
            };
            assert_eq!(places(&now)[..hits.len()], places(&hits));
        }
        a.s.undo().unwrap();
        assert_eq!(a.row(), before);
    }
}

/// The kept pattern is checked with the new length.
#[test]
fn a_list_edit_cannot_make_a_pattern_too_long() {
    let a = open();
    let before = a.row();
    let edit = EventEdit::Replace {
        event: a.region,
        row: EventRow {
            duration: 5_000 * BAR,
            pattern: None,
            ..before.clone()
        },
    };
    let refused = a.s.edit(EditCommand::Event { edit }, None).unwrap_err();
    assert!(refused.to_string().contains("20,000 notes"), "{refused}");
    assert_eq!(a.row(), before);
}

#[test]
fn every_copy_through_the_rows_plays_the_same() {
    let a = open();
    let from = a.row();
    let hits = a.hits(&from);
    assert!(hits.len() > 20);
    let at = |tick| EventRow {
        tick,
        ..from.clone()
    };
    a.edit(EventEdit::Paste {
        seq: a.seq,
        tracks: vec![PasteTrackRow {
            lane: a.lane,
            events: vec![at(4 * BAR)],
        }],
    });
    a.edit(EventEdit::Insert {
        seq: a.seq,
        lane: a.lane,
        events: vec![at(8 * BAR)],
    });
    a.edit(EventEdit::Duplicate {
        events: vec![a.region],
        ticks: 11 * BAR,
        semitones: 0,
    });
    let copy = RegionEdit::Copy {
        regions: vec![a.region],
        delta: 15 * BAR,
        to_lane: None,
    };
    a.s.edit(EditCommand::Region { edit: copy }, None).unwrap();
    let all = a.regions();
    let ticks: Vec<i64> = all.iter().map(|r| r.tick / BAR).collect();
    assert_eq!(ticks, [1, 4, 8, 12, 16]);
    for r in &all {
        assert_eq!(r.pattern, from.pattern);
        assert_eq!(a.hits(r), hits, "at bar {}", r.tick / BAR);
    }
}

#[test]
fn pattern_hits_equal_what_plays() {
    let a = song();
    let s = Session::from_document(a.doc.clone()).unwrap();
    let hits = s.pattern_hits(a.seq.0, a.lane.0).unwrap();
    let (muted, heard): (Vec<PatternHitRow>, Vec<_>) = hits.into_iter().partition(|h| h.muted);
    let mut heard: Notes = heard
        .iter()
        .map(|h| (h.tick, h.length, h.pitch, h.velocity))
        .collect();
    heard.sort_unstable();
    assert!(!heard.is_empty());
    assert_eq!(heard, played(&a.doc, a.seq));
    // The muted row is there, for the editors to show.
    assert!(!muted.is_empty());
    assert!(muted.iter().all(|h| h.row == 9 && h.pitch == 42));
}

#[test]
fn pattern_hits_are_of_the_active_take_and_the_first_pass() {
    let a = song();
    let mut b = Builder::from_doc(a.doc);
    let once = Session::from_document(b.doc().clone()).unwrap();
    let once = once.pattern_hits(a.seq.0, a.lane.0).unwrap();
    b.run(Command::Region(core_model::command::RegionCmd::SetLoop {
        regions: vec![core_model::ids::EventId(a.region)],
        loop_count: LoopCount::Count(3),
    }))
    .unwrap();
    let looped = Session::from_document(b.doc().clone()).unwrap();
    assert_eq!(looped.pattern_hits(a.seq.0, a.lane.0).unwrap(), once);
    b.run(Command::Lane(LaneCmd::AddTake {
        seq: a.seq,
        lane: a.lane,
        name: "Take 2".into(),
    }))
    .unwrap();
    let other = Session::from_document(b.finish()).unwrap();
    assert_eq!(other.pattern_hits(a.seq.0, a.lane.0).unwrap(), []);
    assert!(other.pattern_hits(a.seq.0, 999).is_err());
}

/// A pattern of another song may have row IDs this one never gave out.
#[test]
fn a_pasted_pattern_saves_and_opens() {
    let from = open().row();
    let mut b = Builder::new();
    let (seq, lane) = b.sequence("T", "L", None).unwrap();
    let mut spec: EventSpec = spec(&from).unwrap();
    let EventBody::MidiRegion {
        pattern: Some(p), ..
    } = &mut spec.body
    else {
        panic!("a pattern");
    };
    for r in &mut Arc::make_mut(p).rows {
        r.dest = None;
    }
    b.run(Command::Event(EventCmd::Insert {
        seq,
        lane,
        events: vec![spec],
    }))
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.vizdaw");
    let path = path.to_str().unwrap().to_owned();
    let s = Session::from_document(b.finish()).unwrap();
    let hits = s.pattern_hits(seq.0, lane.0).unwrap();
    s.save_as(path.clone()).unwrap();
    s.close().unwrap();
    let back = Session::open(path).unwrap();
    assert_eq!(back.pattern_hits(seq.0, lane.0).unwrap(), hits);
    back.close().unwrap();
}

#[test]
fn a_block_says_it_is_a_pattern() {
    let s = song();
    let session = Session::from_document(s.doc.clone()).unwrap();
    let rule = vizdaw_ffi::blocks::BlockRule::WholeLane;
    let blocks = session.blocks(s.seq.0, s.lane.0, rule).unwrap();
    let of = |region| blocks.iter().find(|b| b.region == Some(region)).unwrap();
    assert!(of(s.region).pattern);
    let to_notes = vec![vizdaw_ffi::co_producer_fixture::int("region", s.region)];
    session
        .run_translated("pattern.to_notes".into(), to_notes)
        .unwrap();
    let blocks = session.blocks(s.seq.0, s.lane.0, rule).unwrap();
    assert!(blocks.iter().all(|b| !b.pattern));
}

/// The Step Editor's edits, each one undo step.
#[test]
fn the_step_editors_edits_change_what_they_say() {
    let a = open();
    let pattern = |a: &Open| a.row().pattern.unwrap();
    let send = |edit| a.s.edit(EditCommand::Pattern { edit }, None);
    let region = a.region;
    let value = StepCell {
        velocity: 30_000,
        repeats: 2,
    };
    let steps = |step| PatternEdit::SetSteps {
        region,
        row: 4,
        steps: vec![StepValueRow { step, value }],
    };
    let before = pattern(&a);
    send(steps(1)).unwrap();
    let mut want = before.clone();
    want.rows[1].steps[1] = value;
    assert_eq!(pattern(&a), want);
    a.s.undo().unwrap();
    assert_eq!(pattern(&a), before);

    send(PatternEdit::SetRow {
        region,
        row: 3,
        name: Some("Low".into()),
        note: Some(35),
        steps: Some(2),
        size: Some(StepSizeRow::Eighth),
        hit_len: Some(90),
        mute: Some(true),
    })
    .unwrap();
    let r = pattern(&a).rows[0].clone();
    assert_eq!((r.name.as_str(), r.note, r.steps.len()), ("Low", 35, 2));
    assert_eq!((r.size, r.hit_len, r.mute), (StepSizeRow::Eighth, 90, true));
    a.s.undo().unwrap();
    send(PatternEdit::SetSwing { region, swing: 70 }).unwrap();
    assert_eq!(pattern(&a).swing, 70);
    a.s.undo().unwrap();

    for step in [3, 300] {
        assert!(send(steps(step)).is_err(), "step {step}");
    }
    assert_eq!(pattern(&a), before);
}

/// Every path to a row's name keeps the rule of a track's.
#[test]
fn a_rows_name_is_trimmed_and_can_be_read() {
    let a = open();
    let rename = |name: &str| {
        let edit = PatternEdit::SetRow {
            region: a.region,
            row: 3,
            name: Some(name.into()),
            note: None,
            steps: None,
            size: None,
            hit_len: None,
            mute: None,
        };
        a.s.edit(EditCommand::Pattern { edit }, None)
    };
    let name = || a.row().pattern.unwrap().rows[0].name.clone();
    for bad in ["", " ", "a\tb", "\u{200d}"] {
        assert!(rename(bad).is_err(), "{bad:?}");
        assert_eq!(name(), "Row 3");
    }
    rename(" Low ").unwrap();
    assert_eq!(name(), "Low");
}
