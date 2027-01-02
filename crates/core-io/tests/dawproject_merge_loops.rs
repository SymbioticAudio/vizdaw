//! Looped MIDI regions in a merge: the file holds a note per pass, ours one
//! note for them all, so a change to one pass must never take the others
//! away. Each case exports a song, makes the other DAW's file from a copy
//! of it whose loops are written out (as a clip of notes is there), merges
//! it, and asks that the track plays what the file plays.

mod common;

use common::merge::{Strip, Trip, clap, return_file, theirs_of, trip};
use common::package::package_bytes;
use core_engine::fixtures::{BAR, Builder, Q};
use core_io::dawproject::DpTimeline;
use core_io::dawproject::merge::apply::{LABEL, apply_merge};
use core_io::dawproject::merge::decide::{MergePlan, Outcome, Unit, plan};
use core_io::dawproject::merge::text;
use core_io::dawproject::record::projection;
use core_io::report::Report;
use core_model::command::{Command, EventCmd, LaneCmd, RegionCmd, SequenceCmd};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::file::to_json;
use core_model::history::History;
use core_model::ids::{AnyId, EventId, LaneId, SeqId, StepRowId};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::rules::validate;
use core_model::selection::ViewFilter;
use core_model::sequence::SeqLength;
use core_model::time::Tick;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// A note: tick, key, length.
type N = (i64, u8, i64);

const WRITTEN: &str = text::LOOPS_WRITTEN;

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn run(h: &mut History, cmd: Command) -> Vec<EventId> {
    let r = h.execute(&cmd, &ViewFilter::default()).expect("runs");
    r.created
        .iter()
        .filter_map(|i| match i {
            AnyId::Event(e) => Some(*e),
            _ => None,
        })
        .collect()
}

fn changed(doc: &Document, edit: impl FnOnce(&mut History)) -> Document {
    let mut h = History::new(doc.clone());
    edit(&mut h);
    h.doc().clone()
}

fn note((tick, pitch, len): N) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 0x8000, Tick(len)))
}

/// A region with its notes and its loop.
#[derive(Clone, Debug)]
struct R {
    lane: &'static str,
    tick: i64,
    len: i64,
    notes: Vec<N>,
    loops: LoopCount,
}

fn r(lane: &'static str, tick: i64, len: i64, notes: &[N], loops: LoopCount) -> R {
    let notes = notes.to_vec();
    R {
        lane,
        tick,
        len,
        notes,
        loops,
    }
}

const FILL: LoopCount = LoopCount::Fill;
const ONCE: LoopCount = LoopCount::Count(1);

fn times(n: u32) -> LoopCount {
    LoopCount::Count(n)
}

fn lane_id(doc: &Document, seq: SeqId, name: &str) -> LaneId {
    let s = doc.sequence(seq).unwrap();
    s.lanes.iter().find(|l| l.name == name).unwrap().id
}

fn put(h: &mut History, seq: SeqId, x: &R) -> EventId {
    let lane = lane_id(h.doc(), seq, x.lane);
    let made = run(
        h,
        Command::Region(RegionCmd::Insert {
            seq,
            lane,
            tick: Tick(x.tick),
            length: Tick(x.len),
            name: Some("Beat".into()),
            events: x.notes.iter().map(|n| note(*n)).collect(),
        }),
    );
    set_loop(h, made[0], x.loops);
    made[0]
}

fn set_loop(h: &mut History, region: EventId, loop_count: LoopCount) {
    run(
        h,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![region],
            loop_count,
        }),
    );
}

fn lock(h: &mut History, seq: SeqId, bars: i64) {
    let length = SeqLength::Locked(Tick(bars * BAR));
    run(h, Command::Sequence(SequenceCmd::SetLength { seq, length }));
}

/// "Song" with the instrument tracks "Loop" and "Keys" and `regions`,
/// locked to `bars` unless 0.
fn song(regions: &[R], bars: i64) -> (Document, SeqId, Vec<EventId>) {
    let mut b = Builder::new();
    let (d, _) = b.plugin_dest("Synth", clap("org.example.A")).unwrap();
    let (seq, _) = b.sequence("Song", "Loop", Some(d)).unwrap();
    let (d, _) = b.plugin_dest("Keys", clap("org.example.B")).unwrap();
    b.lane(seq, "Keys", Some(d)).unwrap();
    let mut h = History::new(b.finish());
    if bars > 0 {
        lock(&mut h, seq, bars);
    }
    let ids = regions.iter().map(|x| put(&mut h, seq, x)).collect();
    (h.doc().clone(), seq, ids)
}

/// What track `name` plays, sorted.
fn plays(doc: &Document, seq: SeqId, name: &str) -> Vec<N> {
    let p = projection(doc, seq).unwrap();
    let t = p.tracks.iter().find(|t| t.name == name).unwrap();
    let mut n: Vec<N> = t
        .notes_played
        .iter()
        .map(|n| (n.tick, n.pitch, n.duration))
        .collect();
    n.sort();
    n
}

/// The regions of track `name`: event, start, length, loop.
fn regions(doc: &Document, seq: SeqId, name: &str) -> Vec<(EventId, i64, i64, LoopCount)> {
    let l = doc.lane(seq, lane_id(doc, seq, name)).unwrap();
    l.active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::MidiRegion {
                length, loop_count, ..
            } => Some((e.id, e.tick.0, length.0, loop_count)),
            _ => None,
        })
        .collect()
}

/// `region` (its last pass ending at `end`) as the clip of notes the other
/// DAW has for it, changed by `edit`.
fn flat(h: &mut History, seq: SeqId, x: &R, id: EventId, end: i64, edit: impl FnOnce(&mut Vec<N>)) {
    let mut notes = Vec::new();
    let mut at = 0;
    while x.tick + at < end {
        let stop = (x.tick + at + x.len).min(end);
        for &(t, k, d) in &x.notes {
            if (x.tick..x.tick + x.len).contains(&t) && t + at < stop {
                notes.push((t + at, k, d.min(stop - t - at)));
            }
        }
        at += x.len;
    }
    edit(&mut notes);
    run(h, Command::Event(EventCmd::Delete { events: vec![id] }));
    let clip = R {
        len: end - x.tick,
        notes,
        loops: ONCE,
        ..x.clone()
    };
    put(h, seq, &clip);
}

fn plan_for(t: &Trip, there: &Document, ours: &Document) -> MergePlan {
    let path = t.dir.path().join("Back.dawproject");
    let x = trip(there, t.seq).export;
    std::fs::write(&path, package_bytes(&x).unwrap()).unwrap();
    plan(
        t.snapshot.clone(),
        theirs_of(t, &path),
        ours,
        false,
        &never(),
    )
    .expect("plans")
}

fn merged(ours: &Document, p: &MergePlan) -> (History, Report) {
    let mut h = History::new(ours.clone());
    let mut report = Report::default();
    h.begin(LABEL).unwrap();
    apply_merge(&mut h, p, "2026-12-30", &mut report).expect("applies");
    h.commit().unwrap();
    (h, report)
}

fn details(r: &Report, what: &str) -> Vec<String> {
    r.items
        .iter()
        .filter(|i| i.what == what)
        .flat_map(|i| i.details.clone())
        .collect()
}

/// `there` merged into `ours`: valid, one undo step, the same lines in the
/// preview, and nothing left for a second merge of the file.
fn merge(doc: &Document, seq: SeqId, there: &Document, ours: &Document) -> (Document, Report) {
    let t = trip(doc, seq);
    let p = plan_for(&t, there, ours);
    let (mut h, report) = merged(ours, &p);
    assert_eq!(validate(h.doc()), Vec::<String>::new());
    let lines = |r: &Report| {
        [
            WRITTEN,
            text::LOOPS_KEPT,
            text::LOOPS_LONGER,
            text::LOOPS_SHORTER,
            text::PATTERNS_COUNTED,
            text::LOOPS_UNROLLED,
            text::USES_AS_NOTES,
        ]
        .map(|w| details(r, w))
    };
    assert_eq!(lines(&p.report), lines(&report), "preview and merge agree");
    let after = h.doc().clone();
    let again = plan_for(&t, there, &after);
    let (h2, _) = merged(&after, &again);
    assert_eq!(h2.undo_depth(), 0, "{:#?}", again.decisions);
    if to_json(&after).unwrap() != to_json(ours).unwrap() {
        assert_eq!(h.undo_depth(), 1);
        h.undo().unwrap();
    }
    assert_eq!(to_json(h.doc()).unwrap(), to_json(ours).unwrap());
    (after, report)
}

const E: i64 = Q / 2;

/// One case: `regions` (the first is the loop, playing up to `end`), whose
/// played notes theirs changes by `edit`. The track plays theirs' notes
/// after; answers it with whether the region still loops and the lines.
#[track_caller]
fn case(
    regions_: &[R],
    bars: i64,
    end: i64,
    edit: impl FnOnce(&mut Vec<N>),
) -> (Document, SeqId, EventId, bool, Vec<String>) {
    let (doc, seq, ids) = song(regions_, bars);
    let there = changed(&doc, |h| flat(h, seq, &regions_[0], ids[0], end, edit));
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(plays(&after, seq, "Keys"), plays(&there, seq, "Keys"));
    let looped = regions(&after, seq, "Loop")
        .iter()
        .any(|x| x.0 == ids[0] && x.3 != ONCE);
    (after, seq, ids[0], looped, details(&report, WRITTEN))
}

/// The reviewer's case: eight passes of one note, the first one's key
/// changed. All eight notes are there after, in one region of the same
/// place and length, and the report names it.
#[test]
fn one_pass_of_a_loop_until_the_next_region() {
    let x = r("Loop", 0, Q, &[(0, 72, E)], FILL);
    let (after, seq, id, looped, lines) = case(&[x], 2, 2 * BAR, |n| n[0].1 = 74);
    assert_eq!(plays(&after, seq, "Loop").len(), 8);
    assert!(!looped);
    assert_eq!(regions(&after, seq, "Loop"), vec![(id, 0, 2 * BAR, ONCE)]);
    assert_eq!(lines, vec!["Track 'Loop': region 'Beat' at bar 1"]);
}

#[test]
fn one_pass_of_a_counted_loop() {
    let x = r("Loop", BAR, Q, &[(BAR, 72, E)], times(4));
    let (after, seq, id, looped, lines) = case(&[x], 4, 2 * BAR, |n| n[2].1 = 74);
    assert!(!looped);
    assert_eq!(regions(&after, seq, "Loop"), vec![(id, BAR, BAR, ONCE)]);
    assert_eq!(lines, vec!["Track 'Loop': region 'Beat' at bar 2"]);
}

/// A loop cut short by the next region, its last pass half as long, with a
/// note the cut shortens.
#[test]
fn a_loop_the_next_region_cuts_short() {
    let x = r("Loop", 0, 2 * Q, &[(0, 60, 2 * Q), (Q, 62, E)], FILL);
    let next = r("Loop", BAR + Q, BAR, &[(BAR + Q, 40, Q)], ONCE);
    let (.., looped, lines) = case(&[x, next], 4, BAR + Q, |n| n[3].1 = 65);
    assert!(!looped);
    assert_eq!(lines.len(), 1);
}

/// Notes hidden before the region's start and after its end (it was
/// trimmed) stay hidden and stay in the song.
#[test]
fn a_trimmed_region_keeps_its_hidden_notes_hidden() {
    let x = r("Loop", BAR, Q, &[(BAR, 72, E)], FILL);
    let (doc, seq, ids) = song(std::slice::from_ref(&x), 3);
    let doc = changed(&doc, |h| {
        let trim = |start: i64, len: i64| {
            Command::Region(RegionCmd::Trim {
                region: ids[0],
                start: Tick(start),
                length: Tick(len),
            })
        };
        set_loop(h, ids[0], ONCE);
        run(h, trim(BAR - Q, 4 * Q));
        let lane = lane_id(h.doc(), seq, "Loop");
        let events = vec![note((BAR - Q, 30, E)), note((BAR + Q, 31, E))];
        run(h, Command::Event(EventCmd::Insert { seq, lane, events }));
        run(h, trim(BAR, Q));
        set_loop(h, ids[0], FILL);
    });
    assert_eq!(plays(&doc, seq, "Loop").len(), 8);
    let there = changed(&doc, |h| flat(h, seq, &x, ids[0], 3 * BAR, |n| n[5].1 = 74));
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(details(&report, WRITTEN).len(), 1);
    let l = after.lane(seq, lane_id(&after, seq, "Loop")).unwrap();
    let has = |k: u8| {
        l.active()
            .unwrap()
            .events
            .values()
            .any(|e| matches!(e.body, EventBody::Note { pitch, .. } if pitch == k))
    };
    assert!(has(30) && has(31), "the hidden notes stay in the song");
}

/// Two loops on one track, one lying over the other.
#[test]
fn a_loop_that_overlaps_another() {
    let x = r("Loop", 0, Q, &[(0, 72, E)], times(8));
    for other in [times(2), FILL] {
        let y = r("Loop", 2 * Q, 2 * Q, &[(2 * Q, 40, Q)], other);
        let (doc, seq, ids) = song(&[x.clone(), y.clone()], 4);
        let there = changed(&doc, |h| {
            flat(h, seq, &x, ids[0], 2 * BAR, |n| n[1].1 = 74);
            let end = if other == FILL { 4 * BAR } else { 6 * Q };
            flat(h, seq, &y, ids[1], end, |_| {});
        });
        let (after, report) = merge(&doc, seq, &there, &doc);
        assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
        assert!(!details(&report, WRITTEN).is_empty());
    }
}

/// Several notes, each changed in another pass: moved, deleted, and one
/// added.
#[test]
fn several_notes_changed_in_different_passes() {
    let x = r(
        "Loop",
        0,
        BAR,
        &[(0, 60, Q), (Q, 62, Q), (2 * Q, 64, Q)],
        FILL,
    );
    let (.., looped, lines) = case(&[x], 4, 4 * BAR, |n| {
        n[0].1 = 61;
        n[4].0 += E;
        n.remove(8);
        n.push((3 * BAR + 3 * Q, 70, E));
    });
    assert!(!looped);
    assert_eq!(lines.len(), 1);
}

#[test]
fn a_note_removed_in_one_pass() {
    let x = r("Loop", 0, BAR, &[(0, 60, Q), (Q, 62, Q)], FILL);
    let (.., looped, lines) = case(&[x], 4, 4 * BAR, |n| {
        n.remove(3);
    });
    assert!(!looped);
    assert_eq!(lines.len(), 1);
}

#[test]
fn a_note_added_in_one_pass() {
    let x = r("Loop", 0, BAR, &[(0, 60, Q)], FILL);
    let (.., looped, lines) = case(&[x], 4, 4 * BAR, |n| n.push((BAR + Q, 62, Q)));
    assert!(!looped);
    assert_eq!(lines.len(), 1);
}

/// Every pass changed alike: the region keeps its loop, with the change in
/// it, and there is nothing to list. The last pass is cut short.
#[test]
fn every_pass_changed_alike_keeps_the_loop() {
    let x = r("Loop", 0, BAR, &[(0, 60, Q), (Q, 62, Q)], FILL);
    let next = r("Loop", 3 * BAR + Q, BAR, &[(3 * BAR + Q, 40, Q)], ONCE);
    let (after, seq, id, looped, lines) = case(&[x, next], 6, 3 * BAR + Q, |n| {
        for n in n.iter_mut().filter(|n| n.1 == 60) {
            n.1 = 65;
        }
        for k in 0..3 {
            n.push((k * BAR + 3 * Q, 70, E));
        }
    });
    assert!(looped, "{lines:?}");
    assert_eq!(lines, Vec::<String>::new());
    let l = regions(&after, seq, "Loop");
    assert_eq!((l.len(), l[0]), (2, (id, 0, BAR, FILL)));
}

/// A counted loop comes back as one looped clip, edited once for every
/// pass: it stays a loop.
#[test]
fn a_counted_loop_edited_in_its_clip_keeps_the_loop() {
    let x = r("Loop", 0, BAR, &[(0, 60, Q), (Q, 62, Q)], times(3));
    let (doc, seq, ids) = song(std::slice::from_ref(&x), 6);
    let there = changed(&doc, |h| {
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: ids.clone(),
            }),
        );
        let mut y = x.clone();
        y.notes[1] = (2 * Q, 67, Q);
        put(h, seq, &y);
    });
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(
        regions(&after, seq, "Loop"),
        vec![(ids[0], 0, BAR, times(3))]
    );
    assert_eq!(details(&report, WRITTEN), Vec::<String>::new());
}

/// Every note of the region removed: it goes, and nothing is written out.
#[test]
fn a_loop_removed_there_goes() {
    let x = r("Loop", 0, BAR, &[(0, 60, Q)], FILL);
    let y = r("Keys", 0, BAR, &[(0, 40, Q)], ONCE);
    let (doc, seq, ids) = song(&[x, y], 4);
    let there = changed(&doc, |h| {
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: vec![ids[0]],
            }),
        );
    });
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), vec![]);
    assert_eq!(details(&report, WRITTEN), Vec::<String>::new());
}

/// Changed here meanwhile: the track is a conflict, ours stays as it is,
/// loop and all, and theirs' version is a take.
#[test]
fn a_loop_changed_here_too_stays() {
    let x = r("Loop", 0, BAR, &[(0, 60, Q)], FILL);
    let (doc, seq, ids) = song(std::slice::from_ref(&x), 4);
    let there = changed(&doc, |h| flat(h, seq, &x, ids[0], 4 * BAR, |n| n[1].1 = 61));
    let ours = changed(&doc, |h| set_loop(h, ids[0], times(2)));
    let p = plan_for(&trip(&doc, seq), &there, &ours);
    let d = p.decisions.iter().find(|d| d.unit == Unit::Notes).unwrap();
    assert_eq!(d.outcome, Outcome::Conflict);
    let (h, report) = merged(&ours, &p);
    assert_eq!(plays(h.doc(), seq, "Loop"), plays(&ours, seq, "Loop"));
    assert_eq!(
        regions(h.doc(), seq, "Loop"),
        vec![(ids[0], 0, BAR, times(2))]
    );
    assert_eq!(details(&report, text::CONFLICT_TAKE).len(), 1);
    let l = h.doc().lane(seq, lane_id(h.doc(), seq, "Loop")).unwrap();
    let take = l.takes.iter().find(|t| t.id != l.active_take).unwrap();
    let notes = take.events.values();
    let n = notes.filter(|e| matches!(e.body, EventBody::Note { .. }));
    assert_eq!(n.count(), 4, "theirs' version whole");
}

/// A track with its own loop has no edits: ours stays and theirs' version
/// is a take, as before.
#[test]
fn a_loop_on_a_track_with_its_own_loop_stays() {
    let x = r("Loop", 0, Q, &[(0, 60, E)], times(4));
    let (doc, seq, ids) = song(std::slice::from_ref(&x), 4);
    let doc = changed(&doc, |h| {
        let lane = lane_id(h.doc(), seq, "Loop");
        run(
            h,
            Command::Lane(LaneCmd::SetLength {
                seq,
                lane,
                length: Some(Tick(BAR)),
                looped: true,
                locked: false,
            }),
        );
    });
    let there = changed(&doc, |h| {
        let lane = lane_id(h.doc(), seq, "Loop");
        run(
            h,
            Command::Lane(LaneCmd::SetLength {
                seq,
                lane,
                length: None,
                looped: false,
                locked: false,
            }),
        );
        flat(
            h,
            seq,
            &R {
                loops: times(16),
                ..x.clone()
            },
            ids[0],
            4 * BAR,
            |n| n[5].1 = 61,
        )
    });
    let p = plan_for(&trip(&doc, seq), &there, &doc);
    let (h, report) = merged(&doc, &p);
    assert_eq!(plays(h.doc(), seq, "Loop"), plays(&doc, seq, "Loop"));
    assert_eq!(details(&report, text::THEIRS_TAKE).len(), 1);
}

/// A track with a play shift: ticks in the file are not the track's own.
#[test]
fn one_pass_of_a_loop_on_a_shifted_track() {
    let x = r("Loop", BAR, Q, &[(BAR, 72, E)], FILL);
    let (doc, seq, ids) = song(std::slice::from_ref(&x), 3);
    let doc = changed(&doc, |h| {
        let lane = lane_id(h.doc(), seq, "Loop");
        run(
            h,
            Command::Lane(LaneCmd::SetPlayShift {
                seq,
                lane,
                shift: Tick(-100),
            }),
        );
    });
    let there = changed(&doc, |h| flat(h, seq, &x, ids[0], 3 * BAR, |n| n[3].1 = 74));
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(details(&report, WRITTEN).len(), 1);
}

/// Theirs puts a clip over the loop, which has no change of its own: it
/// would stop there now, and play less than their file.
#[test]
fn a_clip_added_over_a_loop_does_not_stop_it() {
    let x = r("Loop", 0, Q, &[(0, 72, E)], FILL);
    let (doc, seq, ids) = song(std::slice::from_ref(&x), 4);
    let there = changed(&doc, |h| {
        flat(h, seq, &x, ids[0], 4 * BAR, |_| {});
        put(h, seq, &r("Loop", BAR, BAR, &[(BAR, 40, BAR)], ONCE));
    });
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(details(&report, WRITTEN).len(), 1);
}

/// Theirs removes the clip that stopped the loop: it does not run on into
/// the gap, which is silent in their file.
#[test]
fn the_clip_after_a_loop_removed_there() {
    let x = r("Loop", 0, Q, &[(0, 72, E)], FILL);
    let y = r("Loop", BAR, BAR, &[(BAR, 40, Q)], ONCE);
    let (doc, seq, ids) = song(&[x.clone(), y], 4);
    let there = changed(&doc, |h| {
        flat(h, seq, &x, ids[0], BAR, |_| {});
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: vec![ids[1]],
            }),
        );
    });
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(details(&report, WRITTEN).len(), 1);
}

/// Theirs changes only another track. When that makes the song shorter the
/// loop is written out, so it loses nothing; when it makes it longer the
/// loop runs on, as a loop until the next region does.
#[test]
fn a_song_theirs_made_shorter_or_longer() {
    let x = r("Loop", 0, BAR, &[(0, 72, E)], FILL);
    let y = r("Keys", 0, BAR, &[(0, 40, Q)], ONCE);
    let z = r("Keys", 3 * BAR, BAR, &[(3 * BAR, 41, Q)], ONCE);
    let (doc, seq, ids) = song(&[x.clone(), y, z], 0);
    assert_eq!(plays(&doc, seq, "Loop").len(), 4);
    let shorter = changed(&doc, |h| {
        flat(h, seq, &x, ids[0], 4 * BAR, |_| {});
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: vec![ids[2]],
            }),
        );
    });
    let (after, report) = merge(&doc, seq, &shorter, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&shorter, seq, "Loop"));
    assert_eq!(details(&report, WRITTEN).len(), 1);

    let longer = changed(&doc, |h| {
        flat(h, seq, &x, ids[0], 4 * BAR, |_| {});
        put(h, seq, &r("Keys", 5 * BAR, BAR, &[(5 * BAR, 42, Q)], ONCE));
    });
    let t = trip(&doc, seq);
    let p = plan_for(&t, &longer, &doc);
    let (h, report) = merged(&doc, &p);
    let line = ["Track 'Loop': region 'Beat' at bar 1"];
    assert_eq!(details(&p.report, text::LOOPS_LONGER), line);
    assert_eq!(details(&report, text::LOOPS_LONGER), line);
    assert_eq!(details(&report, WRITTEN), Vec::<String>::new());
    assert_eq!(regions(h.doc(), seq, "Loop"), vec![(ids[0], 0, BAR, FILL)]);
    assert_eq!(plays(h.doc(), seq, "Loop").len(), 6);
}

/// A locked track keeps its loop, whatever theirs did to the song's length:
/// the merge goes on, and says that the loop now repeats less often.
#[test]
fn a_loop_on_a_locked_track_is_not_written_out() {
    let x = r("Loop", 0, BAR, &[(0, 72, E)], FILL);
    let y = r("Keys", 0, BAR, &[(0, 40, Q)], ONCE);
    let z = r("Keys", 3 * BAR, BAR, &[(3 * BAR, 41, Q)], ONCE);
    let (doc, seq, ids) = song(&[x.clone(), y, z], 0);
    let shorter = changed(&doc, |h| {
        flat(h, seq, &x, ids[0], 4 * BAR, |_| {});
        let events = vec![ids[2]];
        run(h, Command::Event(EventCmd::Delete { events }));
    });
    let lanes = vec![lane_id(&doc, seq, "Loop")];
    let ours = changed(&doc, |h| {
        let (lanes, locked) = (lanes.clone(), true);
        run(h, Command::Lane(LaneCmd::SetLocked { seq, lanes, locked }));
    });
    let (after, report) = merge(&doc, seq, &shorter, &ours);
    assert_eq!(
        after.lane(seq, lanes[0]).unwrap(),
        ours.lane(seq, lanes[0]).unwrap()
    );
    assert_eq!(plays(&after, seq, "Keys"), plays(&shorter, seq, "Keys"));
    assert_eq!(plays(&after, seq, "Loop").len(), 1);
    let line = ["Track 'Loop': region 'Beat' at bar 1"];
    assert_eq!(details(&report, text::LOOPS_SHORTER), line);
    assert_eq!(details(&report, WRITTEN), Vec::<String>::new());
}

/// A pattern has no notes to write out. Where the song gets shorter it keeps
/// the repeats it had, as patterns; on a locked track it stays a loop that
/// repeats less often. Where the song gets longer it plays on. Each is
/// listed.
#[test]
fn a_looped_pattern_keeps_its_repeats() {
    let hits = |on: &[u32]| StepRow {
        id: StepRowId(1),
        name: "Kick".into(),
        note: 36,
        dest: None,
        mute: false,
        size: StepSize::Quarter,
        hit_len: 50,
        steps: (0..4)
            .map(|i| Step {
                velocity: if on.contains(&i) { 0x8000 } else { 0 },
                repeats: 1,
            })
            .collect(),
    };
    const START: i64 = 2 * Q;
    const END: i64 = 4 * BAR;
    let y = r("Keys", 0, BAR, &[(0, 40, Q)], ONCE);
    let z = r("Keys", 3 * BAR, BAR, &[(3 * BAR, 41, Q)], ONCE);
    let (doc, seq, ids) = song(&[y, z], 0);
    let lane = lane_id(&doc, seq, "Loop");
    let doc = changed(&doc, |h| {
        let body = EventBody::MidiRegion {
            length: Tick(BAR),
            name: Some("Beat".into()),
            loop_count: FILL,
            fill_cap: None,
            pattern: Some(Arc::new(StepPattern {
                phase: Tick(0),
                swing: 50,
                rows: vec![hits(&[0, 3])],
            })),
        };
        let events = vec![EventSpec::new(Tick(START), body)];
        run(h, Command::Event(EventCmd::Insert { seq, lane, events }));
    });
    let before = plays(&doc, seq, "Loop");
    assert_eq!(before.len(), 7, "three passes and a half: {before:?}");
    let patterns = |d: &Document| {
        let take = d.lane(seq, lane).unwrap().active().unwrap();
        take.events
            .values()
            .filter(|e| e.pattern().is_some())
            .count()
    };
    let line = ["Track 'Loop': region 'Beat' at bar 1"];
    let none = Vec::<String>::new();

    // The other DAW has the notes it plays.
    let id = regions(&doc, seq, "Loop")[0].0;
    let x = r(
        "Loop",
        START,
        BAR,
        &[(START, 36, E), (START + 3 * Q, 36, E)],
        ONCE,
    );
    let shorter = changed(&doc, |h| {
        flat(h, seq, &x, id, END, |_| {});
        let events = vec![ids[1]];
        run(h, Command::Event(EventCmd::Delete { events }));
    });
    let locked = changed(&doc, |h| {
        let (lanes, locked) = (vec![lane], true);
        run(h, Command::Lane(LaneCmd::SetLocked { seq, lanes, locked }));
    });
    let p = |ours: &Document| merge(&doc, seq, &shorter, ours);

    let (after, report) = p(&doc);
    assert_eq!(plays(&after, seq, "Loop"), before);
    assert_eq!(patterns(&after), 2, "three whole passes and half a one");
    assert_eq!(details(&report, text::PATTERNS_COUNTED), line);
    assert_eq!(details(&report, WRITTEN), none);

    let (after, report) = p(&locked);
    assert_eq!(
        after.lane(seq, lane).unwrap(),
        locked.lane(seq, lane).unwrap()
    );
    assert_eq!(details(&report, text::LOOPS_SHORTER), line);
    assert_eq!(details(&report, text::PATTERNS_COUNTED), none);

    let longer = changed(&doc, |h| {
        flat(h, seq, &x, id, END, |_| {});
        put(h, seq, &r("Keys", 6 * BAR, BAR, &[(6 * BAR, 43, Q)], ONCE));
    });
    let (after, report) = merge(&doc, seq, &longer, &doc);
    assert_eq!(patterns(&after), 1);
    assert!(plays(&after, seq, "Loop").len() > before.len());
    assert_eq!(details(&report, text::LOOPS_LONGER), line);
}

/// Nothing heard changes, but the pattern no longer follows the song: that is
/// said too. On a locked track it still does, and nothing is said.
#[test]
fn a_looped_pattern_that_stops_following_is_named_though_it_sounds_the_same() {
    let hit = |i| Step {
        velocity: if i == 0 { 0x8000 } else { 0 },
        repeats: 1,
    };
    let row = StepRow {
        id: StepRowId(1),
        name: "Kick".into(),
        note: 36,
        dest: None,
        mute: false,
        size: StepSize::Quarter,
        hit_len: 50,
        steps: (0..16).map(hit).collect(),
    };
    let key = |bar: i64, pitch| r("Keys", bar * BAR, BAR, &[(bar * BAR, pitch, Q)], ONCE);
    let (doc, seq, ids) = song(&[key(0, 40), key(6, 41), key(7, 42)], 0);
    let lane = lane_id(&doc, seq, "Loop");
    let doc = changed(&doc, |h| {
        let body = EventBody::MidiRegion {
            length: Tick(4 * BAR),
            name: Some("Beat".into()),
            loop_count: FILL,
            fill_cap: None,
            pattern: Some(Arc::new(StepPattern {
                phase: Tick(0),
                swing: 50,
                rows: vec![row],
            })),
        };
        let events = vec![EventSpec::new(Tick(0), body)];
        run(h, Command::Event(EventCmd::Insert { seq, lane, events }));
    });
    let id = regions(&doc, seq, "Loop")[0].0;
    let x = r("Loop", 0, 4 * BAR, &[(0, 36, E)], ONCE);
    let shorter = changed(&doc, |h| {
        flat(h, seq, &x, id, 8 * BAR, |_| {});
        let events = vec![ids[2]];
        run(h, Command::Event(EventCmd::Delete { events }));
    });
    let locked = changed(&doc, |h| {
        let (lanes, locked) = (vec![lane], true);
        run(h, Command::Lane(LaneCmd::SetLocked { seq, lanes, locked }));
    });
    let fills = |d: &Document| {
        let take = d.lane(seq, lane).unwrap().active().unwrap();
        take.events.values().any(
            |e| matches!(e.body, EventBody::MidiRegion { loop_count, .. } if loop_count == FILL),
        )
    };
    for (ours, follows) in [(&doc, false), (&locked, true)] {
        let (after, report) = merge(&doc, seq, &shorter, ours);
        assert_eq!(plays(&after, seq, "Loop"), plays(&doc, seq, "Loop"));
        assert_eq!(fills(&after), follows);
        let named = details(&report, text::PATTERNS_COUNTED);
        let line = ["Track 'Loop': region 'Beat' at bar 1"];
        assert_eq!(named, line[usize::from(follows)..]);
        assert!(details(&report, text::LOOPS_SHORTER).is_empty());
    }
}

/// A loop inside a used sequence: a change to one of its passes turns the
/// use into the notes it plays.
#[test]
fn one_pass_of_a_loop_inside_a_used_sequence() {
    let (doc, seq, _) = song(&[], 4);
    let mut b = Builder::from_doc(doc);
    let (d, _) = b.plugin_dest("Riff", clap("org.example.C")).unwrap();
    let (riff, rl) = b.sequence("Riff", "R", Some(d)).unwrap();
    let mut h = History::new(b.finish());
    let made = run(
        &mut h,
        Command::Region(RegionCmd::Insert {
            seq: riff,
            lane: rl,
            tick: Tick(0),
            length: Tick(Q),
            name: None,
            events: vec![note((0, 72, E))],
        }),
    );
    set_loop(&mut h, made[0], FILL);
    lock(&mut h, riff, 1);
    let lane = lane_id(h.doc(), seq, "Loop");
    let events = vec![EventSpec::new(Tick(BAR), EventBody::reference(riff))];
    run(
        &mut h,
        Command::Event(EventCmd::Insert { seq, lane, events }),
    );
    let doc = h.doc().clone();
    assert_eq!(plays(&doc, seq, "Loop").len(), 4);
    let there = changed(&doc, |h| {
        let l = h.doc().lane(seq, lane).unwrap();
        let e = l.active().unwrap().events.values().next().unwrap().id;
        run(h, Command::Event(EventCmd::Delete { events: vec![e] }));
        let x = r("Loop", BAR, Q, &[(BAR, 72, E)], times(4));
        let id = put(h, seq, &x);
        flat(h, seq, &x, id, 2 * BAR, |n| n[0].1 = 74);
    });
    let (after, report) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(details(&report, text::USES_AS_NOTES).len(), 1);
}

/// A longer song in which the loop is heard no more often has no line.
#[test]
fn a_longer_song_that_repeats_nothing_more_has_no_line() {
    let x = r("Loop", 0, 2 * BAR, &[(BAR, 72, E)], FILL);
    let y = r("Keys", 0, 4 * BAR, &[(0, 40, Q)], ONCE);
    let (doc, seq, ids) = song(&[x.clone(), y], 0);
    let there = changed(&doc, |h| {
        flat(h, seq, &x, ids[0], 4 * BAR, |_| {});
        put(h, seq, &r("Keys", 4 * BAR, Q, &[(4 * BAR, 42, E)], ONCE));
    });
    let (after, report) = merge(&doc, seq, &there, &doc);
    let end = |d: &Document| core_model::query::seq_length(d, seq).unwrap().0;
    assert_eq!((end(&doc), end(&after)), (4 * BAR, 5 * BAR));
    assert_eq!(plays(&after, seq, "Loop").len(), 2);
    assert_eq!(details(&report, text::LOOPS_LONGER), Vec::<String>::new());
}

/// The first note of each of `keys` one key up, in the file.
fn raise(t: &mut DpTimeline, keys: &mut Vec<i32>) {
    match t {
        DpTimeline::Lanes(l) => l.items.iter_mut().for_each(|i| raise(i, keys)),
        DpTimeline::Clips(c) => {
            for t in c.clips.iter_mut().filter_map(|c| c.content.as_deref_mut()) {
                raise(t, keys);
            }
        }
        DpTimeline::Notes(n) => {
            for x in &mut n.notes {
                if let Some(i) = keys.iter().position(|k| *k == x.key) {
                    keys.remove(i);
                    x.key += 1;
                }
            }
        }
        _ => {}
    }
}

/// `song`'s "Loop" with a use at `at` of a one-bar sequence whose notes ring
/// past what cuts them: a looped region's (key 40, three passes of a beat)
/// past its pass, a plain region's (key 60) past its region. The use plays
/// `passes` times.
fn with_ringing_use(regions: &[R], at: i64, passes: u32) -> (Document, SeqId) {
    let (doc, seq, _) = song(regions, 4);
    let mut b = Builder::from_doc(doc);
    let (d, _) = b.plugin_dest("Riff", clap("org.example.C")).unwrap();
    let (riff, _) = b.sequence("Riff", "Loop", Some(d)).unwrap();
    let mut h = History::new(b.finish());
    put(&mut h, riff, &r("Loop", 0, Q, &[(0, 40, 2 * Q)], times(3)));
    put(&mut h, riff, &r("Loop", 3 * Q, E, &[(3 * Q, 60, Q)], ONCE));
    lock(&mut h, riff, 1);
    let lane = lane_id(h.doc(), seq, "Loop");
    let mut body = EventBody::reference(riff);
    if let EventBody::Reference { loop_count, .. } = &mut body {
        *loop_count = times(passes);
    }
    let events = vec![EventSpec::new(Tick(at), body)];
    run(
        &mut h,
        Command::Event(EventCmd::Insert { seq, lane, events }),
    );
    (h.doc().clone(), seq)
}

/// `doc` merged with its file, the first note of each of `keys` one key up
/// there; merging that file again finds nothing to do.
fn raised(doc: &Document, seq: SeqId, keys: &[i32]) -> (Document, Report) {
    let t = trip(doc, seq);
    let path = return_file(&t, Strip::Nothing, |p, _| {
        let mut left = keys.to_vec();
        let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
        lanes.items.iter_mut().for_each(|i| raise(i, &mut left));
        assert!(left.is_empty(), "{left:?}");
    });
    let plan_of = |ours: &Document| {
        let theirs = theirs_of(&t, &path);
        plan(t.snapshot.clone(), theirs, ours, false, &never()).expect("plans")
    };
    let (h, report) = merged(doc, &plan_of(doc));
    let after = h.doc().clone();
    assert_eq!(validate(&after), Vec::<String>::new());
    let again = plan_of(&after);
    let (h2, _) = merged(&after, &again);
    assert_eq!(h2.undo_depth(), 0, "{:#?}", again.decisions);
    assert_eq!(again.preview.conflicts, 0, "{:#?}", again.decisions);
    (after, report)
}

/// A use turned into notes has them as long as they played, whichever of
/// its regions theirs changed.
#[test]
fn a_use_turned_into_notes_keeps_the_lengths_it_played() {
    let (doc, seq) = with_ringing_use(&[], BAR, 1);
    let mut want = vec![
        (BAR, 40, Q),
        (BAR + Q, 40, Q),
        (BAR + 2 * Q, 40, Q),
        (BAR + 3 * Q, 60, E),
    ];
    assert_eq!(plays(&doc, seq, "Loop"), want);
    for (key, i) in [(60, 3), (40, 0)] {
        want[i].1 += 1;
        let (after, report) = raised(&doc, seq, &[key]);
        assert_eq!(plays(&after, seq, "Loop"), want);
        assert_eq!(details(&report, text::USES_AS_NOTES).len(), 1);
        want[i].1 -= 1;
    }
}

/// The notes of a use lying over the end of a loop written out in the same
/// merge are not cut there.
#[test]
fn a_use_over_a_loop_written_out_keeps_its_notes_whole() {
    let x = r("Loop", 0, Q, &[(0, 72, E)], FILL);
    let next = r("Loop", 3 * BAR, Q, &[(3 * BAR, 90, E)], ONCE);
    let at = 3 * BAR - Q - E;
    let (doc, seq) = with_ringing_use(&[x, next], at, 1);
    let (after, report) = raised(&doc, seq, &[72, 40]);
    let mut want = vec![
        (0, 73, E),
        (3 * BAR, 90, E),
        (at, 41, Q),
        (at + 3 * Q, 60, E),
    ];
    want.extend((1..12).map(|k| (k * Q, 72, E)));
    want.extend((1..3).map(|k| (at + k * Q, 40, Q)));
    want.sort();
    assert_eq!(plays(&after, seq, "Loop"), want);
    assert_eq!(details(&report, WRITTEN).len(), 1);
    assert_eq!(details(&report, text::USES_AS_NOTES).len(), 1);
}

/// `doc`, whose "Loop" has [`with_ringing_use`]'s use at `Q` playing twice,
/// merged with a song in which the first note of the first pass is one key
/// up. The track then plays what it plays there, "Loop"'s `kept` regions are
/// as they were, and the report has one line for the use.
#[track_caller]
fn one_pass_of_a_use(doc: &Document, seq: SeqId, kept: &[(EventId, i64, i64, LoopCount)]) {
    let lane = lane_id(doc, seq, "Loop");
    let there = changed(doc, |h| {
        let l = h.doc().lane(seq, lane).unwrap();
        let used = l.active().unwrap().events.values();
        let uses = used.filter(|e| matches!(e.body, EventBody::Reference { .. }));
        let events = uses.map(|e| e.id).collect();
        run(h, Command::Event(EventCmd::Delete { events }));
        let mut notes = Vec::new();
        for at in [Q, BAR + Q] {
            notes.extend((0..3).map(|k| (at + k * Q, 40, Q)));
            notes.push((at + 3 * Q, 60, E));
        }
        notes[0].1 = 41;
        put(h, seq, &r("Loop", Q, 2 * BAR, &notes, ONCE));
    });
    let want = plays(&there, seq, "Loop");
    assert_eq!(
        want.iter().filter(|n| [40, 41, 60].contains(&n.1)).count(),
        8
    );
    let (after, report) = merge(doc, seq, &there, doc);
    assert_eq!(plays(&after, seq, "Loop"), want);
    let now = regions(&after, seq, "Loop");
    for x in kept {
        assert!(now.contains(x), "{x:?} in {now:?}");
        let mute = |d: &Document| d.event(x.0).unwrap().0.mute;
        assert_eq!(mute(&after), mute(doc));
    }
    assert_eq!(details(&report, text::USES_AS_NOTES).len(), 1);
}

/// The notes of a use that starts inside a muted region are heard, and the
/// region stays as it is.
#[test]
fn a_use_over_a_muted_region_is_heard_as_notes() {
    let x = r("Loop", 0, BAR, &[(0, 72, E)], ONCE);
    let (doc, seq) = with_ringing_use(&[x], Q, 2);
    let kept = regions(&doc, seq, "Loop");
    let doc = changed(&doc, |h| {
        let events = vec![kept[0].0];
        run(h, Command::Event(EventCmd::SetMute { events, mute: true }));
    });
    assert_eq!(plays(&doc, seq, "Loop").len(), 8);
    one_pass_of_a_use(&doc, seq, &kept);
}

/// The notes of a use that starts inside a region that is heard are not cut
/// at its end, where the next region keeps it from growing.
#[test]
fn a_use_over_a_plain_region_keeps_its_notes_whole() {
    let end = 3 * Q + E;
    let x = r("Loop", 0, end, &[(0, 72, E)], ONCE);
    let next = r("Loop", end, E, &[(end, 90, E)], ONCE);
    let (doc, seq) = with_ringing_use(&[x, next], Q, 2);
    one_pass_of_a_use(&doc, seq, &regions(&doc, seq, "Loop"));
}

/// Too many repeats to write out: ours stays whole and is listed.
#[test]
fn a_loop_with_too_many_repeats_is_kept_and_listed() {
    let n = 65_600u32;
    let x = r("Loop", 0, 16, &[(0, 72, 8)], times(n));
    let (doc, seq, ids) = song(std::slice::from_ref(&x), 0);
    let end = i64::from(n) * 16;
    let there = changed(&doc, |h| flat(h, seq, &x, ids[0], end, |v| v[3].1 = 74));
    let p = plan_for(&trip(&doc, seq), &there, &doc);
    let (h, report) = merged(&doc, &p);
    let line = vec!["Track 'Loop': region 'Beat' at bar 1".to_owned()];
    assert_eq!(details(&p.report, text::LOOPS_KEPT), line);
    assert_eq!((p.preview.conflicts, &p.preview.conflict_lines), (1, &line));
    assert_eq!(details(&report, text::LOOPS_KEPT), line);
    assert_eq!(
        regions(h.doc(), seq, "Loop"),
        vec![(ids[0], 0, 16, times(n))]
    );
    assert_eq!(plays(h.doc(), seq, "Loop"), plays(&doc, seq, "Loop"));
}

/// The same songs every run.
struct Seeded(u64);

impl Seeded {
    fn below(&mut self, n: i64) -> i64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        i64::try_from((z ^ (z >> 31)) % n.unsigned_abs()).unwrap()
    }
}

/// Random loops, overlapping or not, and random changes to what they play
/// and to the clips beside them: a track theirs changed plays theirs' file,
/// one it did not loses nothing.
#[test]
fn random_loops_play_as_the_other_file() {
    let (mut wrote, mut kept) = (0, 0);
    for seed in 0..400u64 {
        let mut g = Seeded(seed * 7919 + 3);
        let mut all: Vec<R> = Vec::new();
        for lane in ["Loop", "Keys"] {
            for _ in 0..1 + g.below(3) {
                let (tick, len) = (g.below(12) * Q, (1 + g.below(6)) * E);
                let mut notes: Vec<N> = Vec::new();
                for _ in 0..1 + g.below(3) {
                    let n = (tick + g.below(len / E) * E, 40 + g.below(30) as u8);
                    if notes.iter().all(|x| (x.0, x.1) != n) {
                        notes.push((n.0, n.1, (1 + g.below(4)) * Q / 4));
                    }
                }
                let loops = match g.below(4) {
                    0 => ONCE,
                    1 => times(2 + g.below(4) as u32),
                    _ => FILL,
                };
                all.push(r(lane, tick, len, &notes, loops));
            }
        }
        let bars = [0, 5][usize::try_from(g.below(2)).unwrap()];
        let (doc, seq, ids) = song(&all, bars);
        let song_end = core_model::query::seq_length(&doc, seq).unwrap().0;
        let mut touched: Vec<&str> = Vec::new();
        // Where each region's sound ends, while all of them loop.
        let ends: Vec<i64> = all
            .iter()
            .zip(&ids)
            .map(|(x, id)| {
                let g = core_model::query::loop_ghosts(&doc, *id).unwrap();
                let end = g.last().map_or(x.tick + x.len, |g| g.1.0);
                if x.loops == ONCE || end < song_end {
                    end
                } else {
                    song_end
                }
            })
            .collect();
        let there = changed(&doc, |h| {
            for ((x, id), end) in all.iter().zip(&ids).zip(&ends) {
                let what = g.below(8);
                if what < 5 {
                    touched.push(x.lane);
                }
                let mut pick = |n: usize| usize::try_from(g.below(n as i64)).unwrap();
                flat(h, seq, x, *id, *end, |n| match what {
                    0 => {
                        let i = pick(n.len());
                        n[i].1 += 40;
                    }
                    1 => {
                        n.remove(pick(n.len()));
                    }
                    2 => n.push((x.tick, 100, Q / 4)),
                    3 => {
                        // The first note's key, on every pass.
                        let k = x.notes[0].1;
                        n.iter_mut().filter(|n| n.1 == k).for_each(|n| n.1 += 40);
                    }
                    4 => n.clear(),
                    _ => {}
                });
            }
            if g.below(4) == 0 {
                touched.push("Keys");
                let at = g.below(24) * Q;
                put(h, seq, &r("Keys", at, Q, &[(at, 110, E)], ONCE));
            }
        });
        let t = trip(&doc, seq);
        let p = plan_for(&t, &there, &doc);
        let (mut h, report) = merged(&doc, &p);
        assert_eq!(details(&p.report, WRITTEN), details(&report, WRITTEN));
        wrote += details(&report, WRITTEN).len();
        kept += ids
            .iter()
            .filter(|i| {
                h.doc().event(**i).is_ok_and(|(e, _)| {
                    matches!(e.body, EventBody::MidiRegion { loop_count, .. } if loop_count != ONCE)
                })
            })
            .count();
        assert_eq!(validate(h.doc()), Vec::<String>::new(), "{seed}");
        for lane in ["Loop", "Keys"] {
            let (now, want) = (plays(h.doc(), seq, lane), plays(&there, seq, lane));
            if touched.contains(&lane) {
                assert_eq!(now, want, "{seed} {lane}: {all:#?}");
            } else {
                assert!(want.iter().all(|n| now.contains(n)), "{seed} {lane}");
            }
        }
        if to_json(h.doc()).unwrap() != to_json(&doc).unwrap() {
            assert_eq!(h.undo_depth(), 1);
            h.undo().unwrap();
        }
        assert_eq!(to_json(h.doc()).unwrap(), to_json(&doc).unwrap());
    }
    assert!(wrote > 100 && kept > 100, "{wrote} {kept}");
}

/// Every stored note's key on a track, hidden ones too.
fn keys(doc: &Document, seq: SeqId, lane: LaneId) -> Vec<u8> {
    let l = doc.lane(seq, lane).unwrap();
    let all = l.active().unwrap().events.values();
    all.filter_map(|e| match e.body {
        EventBody::Note { pitch, .. } => Some(pitch),
        _ => None,
    })
    .collect()
}

fn trim(region: EventId, start: i64, length: i64) -> Command {
    Command::Region(RegionCmd::Trim {
        region,
        start: Tick(start),
        length: Tick(length),
    })
}

/// A loop until the next region keeps what a trim hid, wherever that lies:
/// where the loop plays, or past where it stops.
#[test]
fn a_loop_written_out_keeps_notes_hidden_past_its_stop() {
    for hidden_at in [BAR + Q, BAR + 3 * Q] {
        let x = r("Loop", BAR, Q, &[(BAR, 72, E)], FILL);
        let (doc, seq, ids) = song(std::slice::from_ref(&x), 3);
        let lane = lane_id(&doc, seq, "Loop");
        let doc = changed(&doc, |h| {
            set_loop(h, ids[0], ONCE);
            run(h, trim(ids[0], BAR, 4 * Q));
            let events = vec![note((hidden_at, 31, E))];
            run(h, Command::Event(EventCmd::Insert { seq, lane, events }));
            run(h, trim(ids[0], BAR, Q));
            set_loop(h, ids[0], FILL);
            let next = r("Loop", BAR + 2 * Q, Q, &[(BAR + 2 * Q, 40, E)], ONCE);
            put(h, seq, &next);
        });
        let there = changed(&doc, |h| {
            flat(h, seq, &x, ids[0], BAR + 2 * Q, |n| n[1].1 = 74)
        });
        let (after, _) = merge(&doc, seq, &there, &doc);
        assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
        assert!(keys(&after, seq, lane).contains(&31), "{hidden_at}");
    }
}

/// A sequence "Riff" of one region trimmed to two beats, with a note on
/// beat 1 and one hidden on beat 4, used at `uses` bars. The song, its
/// sequence and track, Riff and its track.
fn riff(uses: &[i64]) -> (Document, SeqId, LaneId, SeqId, LaneId) {
    let (doc, seq, _) = song(&[], 4);
    let mut b = Builder::from_doc(doc);
    let (d, _) = b.plugin_dest("Riff", clap("org.example.C")).unwrap();
    let (riff, rl) = b.sequence("Riff", "R", Some(d)).unwrap();
    let mut h = History::new(b.finish());
    let made = run(
        &mut h,
        Command::Region(RegionCmd::Insert {
            seq: riff,
            lane: rl,
            tick: Tick(0),
            length: Tick(BAR),
            name: None,
            events: vec![note((0, 72, E)), note((3 * Q, 31, E))],
        }),
    );
    run(&mut h, trim(made[0], 0, 2 * Q));
    lock(&mut h, riff, 1);
    let lane = lane_id(h.doc(), seq, "Loop");
    let events = uses
        .iter()
        .map(|bar| EventSpec::new(Tick(bar * BAR), EventBody::reference(riff)))
        .collect();
    run(
        &mut h,
        Command::Event(EventCmd::Insert { seq, lane, events }),
    );
    (h.doc().clone(), seq, lane, riff, rl)
}

/// Theirs' longer note, or new note, in a used sequence runs past the end
/// of ours' trimmed region: it plays as theirs has it, and what the trim
/// hid stays stored.
#[test]
fn an_edit_in_a_used_sequence_keeps_its_hidden_notes() {
    let edits: [&[N]; 2] = [
        &[(BAR, 72, 2 * Q + E)],
        &[(BAR, 72, E), (BAR + Q, 74, 2 * Q)],
    ];
    for uses in [&[1][..], &[1, 2]] {
        for want in edits {
            let (doc, seq, lane, riff, rl) = riff(uses);
            let there = changed(&doc, |h| {
                let l = h.doc().lane(seq, lane).unwrap();
                let first = l.active().unwrap().events.values().next().unwrap().id;
                let events = vec![first];
                run(h, Command::Event(EventCmd::Delete { events }));
                put(h, seq, &r("Loop", BAR, BAR, want, ONCE));
            });
            let (after, _) = merge(&doc, seq, &there, &doc);
            assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
            let hidden: Vec<usize> = after
                .sequences()
                .values()
                .filter(|s| s.id != seq)
                .map(|s| {
                    let all = keys(&after, s.id, s.lanes[0].id);
                    all.iter().filter(|k| **k == 31).count()
                })
                .collect();
            assert!(keys(&after, riff, rl).contains(&31), "{uses:?} {want:?}");
            assert_eq!(hidden, vec![1; uses.len()], "{uses:?} {want:?}");
        }
    }
}

/// The track's lock on or off.
fn set_lock(h: &mut History, seq: SeqId, lane: LaneId, locked: bool) {
    let lanes = vec![lane];
    run(h, Command::Lane(LaneCmd::SetLocked { seq, lanes, locked }));
}

/// The same with the used sequence's track locked: the copy made for the
/// use keeps what its trim hid, takes the edit and is locked as well.
#[test]
fn an_edit_in_a_locked_used_sequence_keeps_its_hidden_notes() {
    let (doc, seq, lane, riff, rl) = riff(&[1, 2]);
    let doc = changed(&doc, |h| set_lock(h, riff, rl, true));
    let want = [(BAR, 72, 2 * Q + E), (BAR + Q, 74, 2 * Q)];
    let there = changed(&doc, |h| {
        let l = h.doc().lane(seq, lane).unwrap();
        let events = vec![l.active().unwrap().events.values().next().unwrap().id];
        run(h, Command::Event(EventCmd::Delete { events }));
        put(h, seq, &r("Loop", BAR, BAR, &want, ONCE));
    });
    let (after, _) = merge(&doc, seq, &there, &doc);
    assert_eq!(plays(&after, seq, "Loop"), plays(&there, seq, "Loop"));
    assert_eq!(after.sequence(riff).unwrap(), doc.sequence(riff).unwrap());
    let others = after.sequences().values();
    let copies: Vec<_> = others.filter(|s| s.id != seq && s.id != riff).collect();
    assert_eq!(copies.len(), 1);
    let copy = &copies[0].lanes[0];
    assert!(copy.locked);
    let stored = keys(&after, copies[0].id, copy.id);
    assert_eq!(stored.iter().filter(|k| **k == 31).count(), 1);
}

/// A trimmed region on a locked track keeps its length and all it hides,
/// whatever theirs made of it; one on another track grows with theirs'
/// longer note, and plays as theirs.
#[test]
fn a_trimmed_region_on_a_locked_track_stays() {
    let x = r("Loop", 0, 2 * Q, &[(0, 72, E), (Q, 73, 3 * Q)], ONCE);
    let y = R {
        lane: "Keys",
        ..x.clone()
    };
    let (doc, seq, ids) = song(&[x, y], 4);
    let doc = changed(&doc, |h| {
        for (id, name) in ids.iter().zip(["Loop", "Keys"]) {
            run(h, trim(*id, 0, BAR));
            let lane = lane_id(h.doc(), seq, name);
            let events = vec![note((3 * Q, 31, E))];
            run(h, Command::Event(EventCmd::Insert { seq, lane, events }));
            run(h, trim(*id, 0, 2 * Q));
        }
    });
    let there = changed(&doc, |h| {
        for (id, name) in ids.iter().zip(["Loop", "Keys"]) {
            run(h, Command::Event(EventCmd::Delete { events: vec![*id] }));
            let longer = [(0, 72, 3 * Q), (Q, 73, Q)];
            put(h, seq, &r(name, 0, BAR, &longer, ONCE));
        }
    });
    let lane = lane_id(&doc, seq, "Loop");
    let ours = changed(&doc, |h| set_lock(h, seq, lane, true));
    let (after, _) = merge(&doc, seq, &there, &ours);
    assert_eq!(
        after.lane(seq, lane).unwrap(),
        ours.lane(seq, lane).unwrap()
    );
    assert_eq!(plays(&after, seq, "Loop"), plays(&doc, seq, "Loop"));
    assert_eq!(plays(&after, seq, "Keys"), plays(&there, seq, "Keys"));
}
