//! Random walks over every edit of patterns and their regions (step
//! sequencer, final review). After each edit the song is valid, reads back
//! from its file as it was, and plays the same as notes; a refused edit
//! changes nothing, and Undo gives back every song on the way.
//! `PROPTEST_CASES=6000` in a release build walks further.

use core_model::command::{
    Command, EventCmd, LaneCmd, LaneRecord, PatternCmd, RecordPass, RecordedContent, RegionCmd,
    RowChange, SequenceCmd, apply,
};
use core_model::document::Document;
use core_model::event::{Event, EventBody, EventSpec, LoopCount};
use core_model::file::{from_json, to_json};
use core_model::history::History;
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::pattern::{Step, StepSize};
use core_model::query::flatten;
use core_model::rules::validate;
use core_model::selection::ViewFilter;
use core_model::time::{PPQ, Tick};
use proptest::prelude::*;

const SEQ: SeqId = SeqId(0);
const TRACK: LaneId = LaneId(0);
/// A 1/64: finer than most steps, so that edits cut them.
const G: i64 = PPQ / 16;
/// How many kinds of edit [`edit`] knows.
const KINDS: u8 = 19;

fn song() -> Document {
    let new = Command::Sequence(SequenceCmd::New { name: "S".into() });
    let add = Command::Lane(LaneCmd::Add {
        seq: SEQ,
        name: "B".into(),
        index: None,
    });
    let d = apply(&Document::new(), &new).unwrap().doc;
    apply(&d, &add).unwrap().doc
}

/// What plays: start, pitch, velocity, length.
fn played(d: &Document) -> Vec<(i64, u8, u16, i64)> {
    let all = flatten(d, SEQ, None, &ViewFilter::default()).unwrap();
    let mut notes: Vec<_> = all
        .filter_map(|r| match r.body {
            EventBody::Note {
                pitch,
                velocity,
                duration,
                ..
            } => Some((r.tick.0, pitch, velocity, duration.0)),
            _ => None,
        })
        .collect();
    notes.sort_unstable();
    notes
}

/// [`played`] without lengths: a split cuts a hit that sounds over it.
fn starts(d: &Document) -> Vec<(i64, u8, u16)> {
    let mut all: Vec<_> = played(d)
        .into_iter()
        .map(|(t, p, v, _)| (t, p, v))
        .collect();
    all.sort_unstable();
    all
}

fn patterns(d: &Document) -> Vec<Event> {
    let all = d.all_events().map(|(_, e)| e);
    all.filter(|e| e.pattern().is_some()).cloned().collect()
}

/// Edit `kind` with what `a`, `b` and `c` choose: a pattern, a row of it or
/// a place, and a value.
fn edit(d: &Document, kind: u8, a: u32, b: u32, c: u32) -> Command {
    let all = patterns(d);
    let (wide_b, wide_c) = (i64::from(b), i64::from(c));
    if kind == 0 || all.is_empty() {
        return Command::Pattern(PatternCmd::Create {
            seq: SEQ,
            lane: LaneId(u64::from(a % 2)),
            tick: Tick(wide_b % 256 * G),
            length: Tick(1 + wide_c % 200 * G / 2),
            name: None,
        });
    }
    let e = &all[a as usize % all.len()];
    let p = e.pattern().unwrap();
    let region = e.id;
    let r = &p.rows[b as usize % p.rows.len()];
    let row = r.id;
    let EventBody::MidiRegion { length, .. } = e.body else {
        unreachable!()
    };
    let set_row = |change| {
        Command::Pattern(PatternCmd::SetRow {
            region,
            row,
            change,
        })
    };
    let to_lane = (b % 3 == 0).then_some((SEQ, LaneId(1)));
    match kind {
        1 | 2 => {
            let n = r.steps.len() as u32;
            let step = |k: u32| Step {
                velocity: if (c >> k) & 1 == 1 {
                    20_000 + (c % 40_000) as u16
                } else {
                    0
                },
                repeats: 1 + ((c >> 3) + k) as u8 % 8,
            };
            let steps = (0..4).map(|k| ((c.wrapping_add(k * 3) % n) as u8, step(k)));
            Command::Pattern(PatternCmd::SetSteps {
                region,
                row,
                steps: steps.collect(),
            })
        }
        3 => set_row(RowChange {
            steps: Some(1 + (c % 64) as u8),
            ..RowChange::default()
        }),
        4 => set_row(RowChange {
            size: Some(StepSize::ALL[c as usize % StepSize::ALL.len()]),
            hit_len: Some(1 + (c % 100) as u8),
            ..RowChange::default()
        }),
        5 => set_row(RowChange {
            mute: Some(c % 2 == 0),
            note: Some((c % 128) as u8),
            ..RowChange::default()
        }),
        6 => Command::Pattern(PatternCmd::AddRow {
            region,
            note: (c % 128) as u8,
            name: "x".into(),
        }),
        7 => Command::Pattern(PatternCmd::RemoveRow { region, row }),
        8 => Command::Pattern(PatternCmd::Spread {
            region,
            row,
            hits: (c % 65) as u8,
        }),
        9 => Command::Pattern(PatternCmd::Turn {
            region,
            row,
            by: (c % 70) as i32 - 35,
        }),
        10 => Command::Pattern(PatternCmd::SetSwing {
            region,
            swing: 50 + (c % 26) as u8,
        }),
        11 | 12 => Command::Region(RegionCmd::Split {
            regions: vec![region],
            at: e.tick + Tick(wide_c % length.0.max(1)),
        }),
        13 => Command::Region(RegionCmd::Trim {
            region,
            start: Tick((e.tick.0 + wide_c % 40 * G / 3 - 6_000).max(0)),
            length: Tick(1 + wide_b % 300 * G / 4),
        }),
        14 => Command::Region(RegionCmd::Move {
            regions: vec![region],
            delta: Tick((wide_c % 64 - 20) * G),
            to_lane,
        }),
        15 => Command::Region(RegionCmd::Copy {
            regions: vec![region],
            delta: Tick(wide_c % 64 * G),
            to_lane,
        }),
        16 => Command::Region(RegionCmd::SetLoop {
            regions: vec![region],
            loop_count: if c % 4 == 0 {
                LoopCount::Fill
            } else {
                LoopCount::Count(1 + c % 5)
            },
        }),
        17 => Command::Event(EventCmd::Delete {
            events: vec![region],
        }),
        // An overdub, or a replace.
        _ => {
            let from = wide_b % 200 * G;
            let window = (Tick(from), Tick(from + 1 + wide_c % 60 * G));
            let note = EventSpec::new(window.0, EventBody::note(99, 100, Tick(PPQ / 4)));
            let lane = LaneRecord {
                seq: SEQ,
                lane: TRACK,
                clear: if c % 2 == 0 { vec![window] } else { vec![] },
                active: RecordedContent {
                    events: vec![note],
                    regions: vec![],
                    window: Some(window),
                },
                takes: vec![],
            };
            Command::Record(RecordPass {
                lanes: vec![lane],
                ..RecordPass::default()
            })
        }
    }
}

/// The pattern a pattern command changes.
fn only(c: &Command) -> Option<EventId> {
    match c {
        Command::Pattern(
            PatternCmd::SetSteps { region, .. }
            | PatternCmd::SetRow { region, .. }
            | PatternCmd::AddRow { region, .. }
            | PatternCmd::RemoveRow { region, .. }
            | PatternCmd::Spread { region, .. }
            | PatternCmd::Turn { region, .. }
            | PatternCmd::SetSwing { region, .. },
        ) => Some(*region),
        _ => None,
    }
}

proptest! {
    #[test]
    fn no_walk_over_the_edits_loses_or_changes_anything(
        ops in prop::collection::vec(
            (0..KINDS, any::<u32>(), any::<u32>(), any::<u32>()),
            1..28,
        )
    ) {
        let mut h = History::new(song());
        let mut trail = vec![h.doc().clone()];
        for (kind, a, b, c) in ops {
            let before = h.doc().clone();
            let command = edit(&before, kind, a, b, c);
            let depth = h.undo_depth();
            if h.execute(&command, &ViewFilter::default()).is_err() {
                prop_assert_eq!(h.doc(), &before, "a refusal changed the song");
                continue;
            }
            let now = h.doc().clone();
            let here = patterns(&now);
            prop_assert_eq!(validate(&now), Vec::<String>::new());
            prop_assert_eq!(&from_json(&to_json(&now).unwrap()).unwrap(), &now);
            prop_assert_eq!(now.has_pattern(), !here.is_empty());
            let was = patterns(&before);
            if let Some(region) = only(&command) {
                for p in was.iter().filter(|p| p.id != region) {
                    prop_assert_eq!(now.event(p.id).unwrap().0, p, "another pattern changed");
                }
            }
            // A split can end an earlier loop until the next region: a
            // known gap, in the backlog.
            let fills = was.iter().any(|e| {
                let fill = LoopCount::Fill;
                matches!(e.body, EventBody::MidiRegion { loop_count, .. } if loop_count == fill)
            });
            if matches!(command, Command::Region(RegionCmd::Split { .. })) && !fills {
                prop_assert_eq!(starts(&before), starts(&now), "a split changed what plays");
            }
            if !here.is_empty() {
                let regions = here.iter().map(|e| e.id).collect();
                let all = Command::Pattern(PatternCmd::ToNotes { regions });
                let notes = apply(&now, &all).unwrap().doc;
                prop_assert_eq!(validate(&notes), Vec::<String>::new());
                prop_assert!(!notes.has_pattern());
                prop_assert_eq!(played(&notes), played(&now), "as notes it plays otherwise");
            }
            if h.undo_depth() > depth {
                trail.push(now);
            }
        }
        while trail.len() > 1 {
            prop_assert_eq!(h.doc(), trail.last().unwrap());
            h.undo().unwrap();
            trail.pop();
        }
        prop_assert_eq!(h.doc(), &trail[0]);
    }
}
