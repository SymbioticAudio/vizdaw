//! Trimmed notes beside patterns and locked tracks. A trim cuts notes for
//! good once the region grows (`trim_stays_cut.rs`), but a pattern holds
//! steps: they come back when it grows, and no note makes its home there.

use core_model::command::{
    Command, EventCmd, LaneCmd, LaneRecord, NOTES_HIDDEN, PatternCmd, RecordPass, RecordedContent,
    RegionCmd, SequenceCmd, apply,
};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{Event, EventBody, EventSpec, LoopCount};
use core_model::history::History;
use core_model::ids::{EventId, LaneId, SeqId, StepRowId};
use core_model::midi_region::window;
use core_model::modify::{Modify, Transpose};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::query::flatten;
use core_model::rule::SelectMode;
use core_model::rules::validate;
use core_model::selection::{Selection, ViewFilter};
use core_model::time::Tick;
use proptest::prelude::*;
use std::sync::Arc;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const S: SeqId = SeqId(0);
const L0: LaneId = LaneId(0);
/// The pattern's note.
const KICK: u8 = 36;
const PATTERNS_LEFT: &str = "attern";

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

fn said(d: &Document, c: &Command) -> Vec<String> {
    apply(d, c).unwrap().report.warnings
}

fn no(d: &Document, c: &Command) -> String {
    apply(d, c).unwrap_err().to_string()
}

fn song() -> Document {
    run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
}

fn note(tick: i64, pitch: u8, dur: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 0x8000, Tick(dur)))
}

/// A pattern of three quarter steps, the first two on, so a wrong phase
/// shows after one bar.
fn beat(tick: i64, length: i64) -> EventSpec {
    let step = |velocity| Step {
        velocity,
        repeats: 1,
    };
    let row = StepRow {
        id: StepRowId(0),
        name: "Kick".into(),
        note: KICK,
        dest: None,
        mute: false,
        size: StepSize::Quarter,
        hit_len: 50,
        steps: vec![step(40_000), step(20_000), step(0)],
    };
    let body = EventBody::MidiRegion {
        length: Tick(length),
        name: Some("Beat".into()),
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: Some(Arc::new(StepPattern {
            phase: Tick(0),
            swing: 50,
            rows: vec![row],
        })),
    };
    EventSpec::new(Tick(tick), body)
}

fn add_beat(d: &Document, tick: i64, length: i64) -> (Document, EventId) {
    let d = run(
        d,
        Command::Event(EventCmd::Insert {
            seq: S,
            lane: L0,
            events: vec![beat(tick, length)],
        }),
    );
    let id = events(&d)
        .iter()
        .filter(|e| e.pattern().is_some())
        .map(|e| e.id)
        .max()
        .unwrap();
    (d, id)
}

/// `d` with a region `[a, b)` owning `events`, in the window or not.
fn with_region(
    d: &Document,
    (a, b): (i64, i64),
    events: Vec<EventSpec>,
) -> (Document, EventId, Vec<EventId>) {
    let mut repr = DocumentRepr::from(d.clone());
    let region = EventId(repr.counters.event);
    let lane = &mut repr.sequences[0].lanes[0];
    let active = lane.active_take;
    let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
    let r = EventSpec::new(Tick(a), EventBody::midi_region(Tick(b - a))).with_id(region);
    take.events.insert(r.key(), r);
    let mut ids = Vec::new();
    for (i, spec) in events.into_iter().enumerate() {
        let id = EventId(region.0 + 1 + i as u64);
        let mut e = spec.with_id(id);
        e.region = Some(region);
        take.events.insert(e.key(), e);
        ids.push(id);
    }
    repr.counters.event = region.0 + 1 + ids.len() as u64;
    (Document::from_parts(repr).unwrap(), region, ids)
}

/// A bar trimmed from two: a note (60) the end cuts, a short one (62), and
/// one (64) hidden in bar 2.
fn trimmed() -> (Document, EventId, [EventId; 3]) {
    let notes = vec![
        note(2 * Q, 60, 4 * Q),
        note(Q, 62, Q),
        note(BAR + 2 * Q, 64, Q),
    ];
    let (d, r, ids) = with_region(&song(), (0, BAR), notes);
    (d, r, [ids[0], ids[1], ids[2]])
}

fn trim(region: EventId, (a, b): (i64, i64)) -> Command {
    Command::Region(RegionCmd::Trim {
        region,
        start: Tick(a),
        length: Tick(b - a),
    })
}

fn resize(events: &[EventId], delta: i64) -> Command {
    Command::Event(EventCmd::Resize {
        events: events.to_vec(),
        delta: Tick(delta),
    })
}

fn split(region: EventId, at: i64) -> Command {
    Command::Region(RegionCmd::Split {
        regions: vec![region],
        at: Tick(at),
    })
}

fn to_notes(region: EventId) -> Command {
    Command::Pattern(PatternCmd::ToNotes {
        regions: vec![region],
    })
}

fn from_notes(region: EventId) -> Command {
    Command::Pattern(PatternCmd::FromNotes { region })
}

fn overdub(window: (i64, i64), notes: Vec<EventSpec>) -> Command {
    Command::Record(RecordPass {
        lanes: vec![LaneRecord {
            seq: S,
            lane: L0,
            clear: Vec::new(),
            active: RecordedContent {
                events: notes,
                regions: Vec::new(),
                window: Some((Tick(window.0), Tick(window.1))),
            },
            takes: Vec::new(),
        }],
        ..RecordPass::default()
    })
}

fn modify(d: &Document, events: &[EventId], m: Modify) -> Result<(Document, Vec<String>), String> {
    let mut h = History::new(d.clone());
    let mut selection = Selection::default();
    selection.lanes.insert((S, L0));
    selection.events.extend(events.iter().copied());
    h.set_selection(selection);
    let modify = Command::SelectAndModify {
        rule: None,
        mode: SelectMode::Select,
        modify: Some(m),
        to_copy: false,
    };
    let r = h
        .execute(&modify, &ViewFilter::default())
        .map_err(|e| e.to_string())?;
    Ok((h.doc().clone(), r.warnings))
}

fn events(d: &Document) -> Vec<Event> {
    let lane = d.lane(S, L0).unwrap();
    lane.active().unwrap().events.values().cloned().collect()
}

fn ev(d: &Document, id: EventId) -> Event {
    d.event(id).unwrap().0.clone()
}

fn win(d: &Document, id: EventId) -> (i64, i64) {
    let (a, b) = window(&ev(d, id)).unwrap();
    (a.0, b.0)
}

fn flat(d: &Document) -> Vec<(i64, u8, i64, u16)> {
    let mut out: Vec<_> = flatten(d, S, None, &ViewFilter::default())
        .unwrap()
        .filter_map(|r| match r.body {
            EventBody::Note {
                pitch,
                duration,
                velocity,
                ..
            } => Some((r.tick.0, pitch, duration.0, velocity)),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// The notes that play, but for the pattern's: `(tick, pitch, duration)`.
fn notes(d: &Document) -> Vec<(i64, u8, i64)> {
    let all = flat(d).into_iter().filter(|n| n.1 != KICK);
    all.map(|(t, p, l, _)| (t, p, l)).collect()
}

fn hits(d: &Document) -> Vec<(i64, u8, i64, u16)> {
    flat(d).into_iter().filter(|n| n.1 == KICK).collect()
}

/// Whether nothing is stored in a pattern, and the song is sound.
fn sound(d: &Document) -> bool {
    let all = events(d);
    let home = |e: &Event| e.region.map(|r| d.event(r).unwrap().0.pattern().is_some());
    validate(d).is_empty() && !all.iter().any(|e| home(e) == Some(true))
}

#[test]
fn a_patterns_steps_come_back_when_it_grows() {
    let (d, id) = add_beat(&song(), 0, 4 * BAR);
    for (a, b) in [(0, BAR + Q), (BAR, 4 * BAR), (Q + 77, 2 * BAR + 5)] {
        let cut = run(&d, trim(id, (a, b)));
        let inside: Vec<_> = hits(&d)
            .into_iter()
            .filter(|h| a <= h.0 && h.0 < b)
            .map(|h| (h.0, h.1, h.2.min(b - h.0), h.3))
            .collect();
        assert_eq!(hits(&cut), inside, "the steps stay where they were");
        let grow = trim(id, (0, 4 * BAR));
        assert_eq!(said(&cut, &grow), [""; 0], "nothing was removed");
        assert_eq!(hits(&run(&cut, grow)), hits(&d));
    }
}

#[test]
fn a_split_patterns_pieces_grow_with_their_steps() {
    let (d, id) = add_beat(&song(), 0, 2 * BAR);
    let cut = run(&d, split(id, 5 * Q));
    assert_eq!(hits(&cut), hits(&d));
    let piece = events(&cut).iter().find(|e| e.id != id).unwrap().id;
    // Each piece over the other's place plays the steps that were there.
    for (gone, kept) in [(piece, id), (id, piece)] {
        let events = vec![gone];
        let one = run(&cut, Command::Event(EventCmd::Delete { events }));
        let grown = run(&one, trim(kept, (0, 2 * BAR)));
        assert_eq!(hits(&grown), hits(&d));
    }
}

/// A pattern made notes is a region like any other: what a trim cuts there
/// stays cut, where the pattern's steps would have come back.
#[test]
fn a_trimmed_pattern_made_notes_is_cut_like_notes() {
    let (d, id) = add_beat(&song(), 0, 2 * BAR);
    let d = run(&d, trim(id, (0, BAR + Q / 4)));
    let made = run(&d, to_notes(id));
    assert_eq!(hits(&made), hits(&d));
    assert_eq!(
        events(&made).len(),
        1 + hits(&d).len(),
        "no note for a step past the end"
    );
    let grown = run(&made, trim(id, (0, 2 * BAR)));
    assert_eq!(hits(&grown), hits(&d), "nothing came back");

    let cut = run(&made, trim(id, (0, 3 * Q + Q / 4)));
    let grow = trim(id, (0, 2 * BAR));
    assert_eq!(
        said(&cut, &grow),
        ["1 note hidden by the trim was removed."]
    );
    let grown = run(&cut, grow);
    assert_eq!(hits(&grown), hits(&cut));
    assert_eq!(hits(&grown).last().unwrap().2, Q / 4, "as the end cut it");
}

/// Made a pattern, a trimmed region takes what is heard; grown, the
/// pattern repeats its steps and not what was hidden.
#[test]
fn a_trimmed_region_made_a_pattern_forgets_its_hidden_notes() {
    let (d, r, _) = trimmed();
    let made = run(&d, from_notes(r));
    let at = |d: &Document| notes(d).iter().map(|n| (n.0, n.1)).collect::<Vec<_>>();
    assert_eq!(at(&made), at(&d));
    let grown = run(&made, trim(r, (0, 2 * BAR)));
    assert_eq!(
        at(&grown),
        [(Q, 62), (2 * Q, 60), (BAR + Q, 62), (BAR + 2 * Q, 60)]
    );
    assert!(sound(&grown));
}

/// A note made longer, moved or recorded next to, and over, a pattern.
#[test]
fn a_pattern_is_never_a_trimmed_notes_home() {
    let (d, r, [held, short, hidden]) = trimmed();
    // Right behind the region: it cannot grow into the pattern's place, so
    // its end still cuts the note and hides what it hid.
    let (near, beat) = add_beat(&d, BAR, BAR);
    let after = run(&near, resize(&[short], 4 * Q));
    assert_eq!(win(&after, r), (0, BAR));
    assert_eq!(notes(&after), [(Q, 62, 3 * Q), (2 * Q, 60, 2 * Q)]);
    assert!(after.event(hidden).is_ok());
    assert_eq!(ev(&after, beat), ev(&near, beat));
    assert!(sound(&after));
    // A cut note moved into the pattern's place gets a region there.
    let mv = Command::Event(EventCmd::Nudge {
        events: vec![held],
        ticks: Tick(3 * Q),
        semitones: 0,
    });
    let after = run(&near, mv);
    let home = ev(&after, held).region.unwrap();
    assert!(home != beat && home != r);
    assert_eq!(notes(&after), [(Q, 62, Q), (5 * Q, 60, 2 * Q)]);
    assert_eq!(hits(&after), hits(&near));
    assert!(sound(&after));
    // Recorded over it.
    let after = run(&near, overdub((BAR, 2 * BAR), vec![note(BAR + Q, 90, Q)]));
    assert_eq!(notes(&after).len(), 3, "{:?}", notes(&after));
    assert_eq!(hits(&after), hits(&near));
    assert!(after.event(hidden).is_ok());
    assert!(sound(&after));

    // A pattern on top of the trimmed region: the region stays the home of
    // its own note, and grows. A recording that would bring back what the
    // trim hid gets a region of its own, as it does without the pattern.
    let (over, beat) = add_beat(&d, 2 * Q, Q);
    let pass = overdub((2 * Q, 6 * Q), vec![note(2 * Q, 90, 3 * Q)]);
    for (c, grows) in [(resize(&[short], 4 * Q), true), (pass, false)] {
        let after = run(&over, c);
        let end = if grows { 2 * BAR } else { BAR };
        assert_eq!(win(&after, r), (0, end));
        assert_eq!(after.event(hidden).is_ok(), !grows);
        assert!(notes(&after).contains(&(2 * Q, 60, 2 * Q)), "still cut");
        assert_eq!(hits(&after), hits(&over));
        assert_eq!(ev(&after, beat), ev(&over, beat));
        assert!(sound(&after));
    }
}

/// An edit that names a pattern, a hidden note and a heard one changes the
/// last, and says that the pattern did not change. Without it the refusal
/// is the pattern's when one is there.
#[test]
fn an_edit_of_a_pattern_and_hidden_notes() {
    let (d, _, [_, short, hidden]) = trimmed();
    let (d, beat) = add_beat(&d, 2 * BAR, BAR);
    let edits = |events: Vec<EventId>| {
        [
            Command::Event(EventCmd::SetVelocity {
                events: events.clone(),
                velocity: 77,
            }),
            Command::Event(EventCmd::SetPitch {
                events: events.clone(),
                pitch: 70,
            }),
            resize(&events, -Q / 2),
        ]
    };
    for c in edits(vec![beat, hidden, short]) {
        let w = said(&d, &c);
        assert!(w.len() == 1 && w[0].contains(PATTERNS_LEFT), "{w:?}");
        let after = run(&d, c);
        assert_ne!(ev(&after, short), ev(&d, short));
        assert_eq!(ev(&after, hidden), ev(&d, hidden));
        assert_eq!(ev(&after, beat), ev(&d, beat));
    }
    for c in edits(vec![beat, hidden]) {
        assert!(no(&d, &c).contains(PATTERNS_LEFT), "{}", no(&d, &c));
    }
    for c in edits(vec![hidden]) {
        assert!(no(&d, &c).contains(NOTES_HIDDEN));
    }
    // A transposition moves the pattern's rows, and not the hidden note.
    let up = Command::Event(EventCmd::Nudge {
        events: vec![beat, hidden],
        ticks: Tick(0),
        semitones: 2,
    });
    let after = run(&d, up);
    assert_eq!(ev(&after, hidden), ev(&d, hidden));
    assert_ne!(ev(&after, beat), ev(&d, beat));

    let (after, w) = modify(
        &d,
        &[beat, hidden, short],
        Modify::Transpose(Transpose::Invert { axis: 60 }),
    )
    .unwrap();
    assert!(w.iter().any(|w| w.contains(PATTERNS_LEFT)), "{w:?}");
    assert_eq!(ev(&after, hidden), ev(&d, hidden));
    assert_ne!(ev(&after, short), ev(&d, short));
}

/// Whether an edit would have changed a pattern does not depend on a note
/// that is hidden: the last hit has nothing to be held up to.
#[test]
fn a_hidden_note_does_not_count_for_what_a_pattern_would_do() {
    let (d, _, [_, short, hidden]) = trimmed();
    let (d, beat) = add_beat(&d, BAR, Q);
    let (_, without) = modify(&d, &[beat, short], Modify::Legato).unwrap();
    assert_eq!(without, [""; 0]);
    let (after, w) = modify(&d, &[beat, short, hidden], Modify::Legato).unwrap();
    assert_eq!(w, without);
    assert_eq!(ev(&after, hidden), ev(&d, hidden));
}

fn lock(lane: LaneId) -> Command {
    Command::Lane(LaneCmd::SetLocked {
        seq: S,
        lanes: vec![lane],
        locked: true,
    })
}

/// On a locked track a trimmed region neither grows, joins nor takes a
/// recording; beside one, it does, and the locked track's own hidden notes
/// and pattern stay as they are.
#[test]
fn growth_and_locks() {
    let (d, r, [_, short, hidden]) = trimmed();
    let (d, _) = add_beat(&d, 3 * BAR, BAR);
    let (d, other, _) = with_region(&d, (BAR, 2 * BAR), vec![note(BAR, 70, Q)]);
    // The same track twice, the second one locked.
    let twice = run(&d, Command::Lane(LaneCmd::Duplicate { seq: S, lane: L0 }));
    let copy = twice.sequence(S).unwrap().lanes[1].id;
    let beside = run(&twice, lock(copy));
    let locked = run(&d, lock(L0));
    let was = beside.lane(S, copy).unwrap().clone();
    let edits = [
        trim(r, (0, BAR - Q)),
        Command::Region(RegionCmd::Join {
            regions: vec![r, other],
        }),
        overdub((Q, 2 * BAR), vec![note(Q, 90, 4 * Q)]),
        from_notes(r),
    ];
    for c in edits {
        let free = run(&d, c.clone());
        let after = run(&beside, c.clone());
        assert_eq!(after.lane(S, copy).unwrap(), &was);
        let of = |d: &Document| {
            let all = events(d).into_iter();
            all.map(|e| (e.tick, format!("{:?}", e.body)))
                .collect::<Vec<_>>()
        };
        assert_eq!(of(&after).len(), of(&free).len(), "as without the lock");
        assert!(no(&locked, &c).contains("lock"), "{}", no(&locked, &c));
    }
    // And a growth that takes a hidden note away.
    let (one, r, _) = trimmed();
    let locked = run(&one, lock(L0));
    for c in [trim(r, (0, 2 * BAR)), resize(&[short], 4 * Q)] {
        assert!(run(&one, c.clone()).event(hidden).is_err());
        assert!(no(&locked, &c).contains("lock"));
    }
}

#[derive(Debug, Clone)]
enum Op {
    Trim(usize, i64, i64),
    Split(usize, i64),
    Resize(usize, i64),
    Nudge(usize, i64, i8),
    Velocity(usize, usize),
    Record(i64, i64),
    Convert(usize),
    Join(usize, usize),
}

fn op() -> impl Strategy<Value = Op> {
    let (i, at) = (0usize..40, 0i64..48);
    prop_oneof![
        (i.clone(), at.clone(), 1i64..24).prop_map(|(i, a, l)| Op::Trim(i, a, l)),
        (i.clone(), at.clone()).prop_map(|(i, a)| Op::Split(i, a)),
        (i.clone(), -8i64..24).prop_map(|(i, d)| Op::Resize(i, d)),
        (i.clone(), -16i64..24, -2i8..3).prop_map(|(i, t, s)| Op::Nudge(i, t, s)),
        (i.clone(), i.clone()).prop_map(|(i, j)| Op::Velocity(i, j)),
        (at, 1i64..12).prop_map(|(a, l)| Op::Record(a, l)),
        i.clone().prop_map(Op::Convert),
        (i.clone(), i).prop_map(|(i, j)| Op::Join(i, j)),
    ]
}

/// A quarter of a beat.
const E: i64 = Q / 4;

fn command(d: &Document, op: &Op) -> Option<Command> {
    let all = events(d);
    let any = |i: usize| all.get(i % all.len().max(1)).map(|e| e.id);
    let regions: Vec<&Event> = all.iter().filter(|e| window(e).is_some()).collect();
    let region = |i: usize| regions.get(i % regions.len().max(1)).copied();
    Some(match *op {
        Op::Trim(i, a, l) => trim(region(i)?.id, (a * E, (a + l) * E)),
        Op::Split(i, at) => split(region(i)?.id, at * E),
        Op::Resize(i, by) => resize(&[any(i)?], by * E),
        Op::Nudge(i, t, semitones) => Command::Event(EventCmd::Nudge {
            events: vec![any(i)?],
            ticks: Tick(t * E),
            semitones,
        }),
        Op::Velocity(i, j) => Command::Event(EventCmd::SetVelocity {
            events: vec![any(i)?, any(j)?],
            velocity: 99,
        }),
        Op::Record(a, l) => overdub((a * E, (a + l) * E), vec![note(a * E, 90, l * E)]),
        Op::Convert(i) => {
            let r = region(i)?;
            if r.pattern().is_some() {
                to_notes(r.id)
            } else {
                from_notes(r.id)
            }
        }
        Op::Join(i, j) => Command::Region(RegionCmd::Join {
            regions: vec![region(i)?.id, region(j)?.id],
        }),
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Any edits of trimmed notes and patterns on one track: no note is
    /// ever in a pattern, and an edit that names no pattern changes none.
    #[test]
    fn patterns_hold_no_notes_whatever_the_edit(ops in proptest::collection::vec(op(), 1..14)) {
        let (d, ..) = trimmed();
        let (d, _) = add_beat(&d, BAR, BAR);
        let (mut d, _) = add_beat(&d, 2 * Q, Q);
        for op in &ops {
            let Some(c) = command(&d, op) else { continue };
            let Ok(done) = apply(&d, &c) else { continue };
            prop_assert!(sound(&done.doc), "{c:?}");
            if matches!(op, Op::Resize(..) | Op::Velocity(..) | Op::Record(..) | Op::Join(..)) {
                prop_assert_eq!(beats(&done.doc), beats(&d), "{:?}", c);
            }
            d = done.doc;
        }
    }
}

/// The track's pattern regions, as they are stored.
fn beats(d: &Document) -> Vec<Event> {
    let all = events(d).into_iter();
    all.filter(|e| e.pattern().is_some()).collect()
}
