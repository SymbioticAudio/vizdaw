//! Pattern commands (step sequencer plan Task 6): edits of rows and steps,
//! and converting a pattern to notes and back.

use core_model::command::pattern::{
    FIRST_ROWS_ONLY, NEEDS_ONE_ROW, NOT_A_PATTERN, NOT_NOTES, ONLY_NOTES, OWN_CHANNEL,
    QUANTIZE_APPLIES, SILENT_NOTES, TOO_MANY_ROWS, TOO_MANY_STEPS,
};
use core_model::command::{
    Applied, Command, DrumCmd, EventCmd, LaneCmd, PatternCmd, ReferenceCmd, RegionCmd, RoutingCmd,
    RowChange, SequenceCmd, apply,
};
use core_model::document::{DestKind, Document};
use core_model::event::{
    Event, EventBody, EventSpec, LoopCount, NoteAttribute, PerNoteCtl, PerNoteKind,
};
use core_model::history::History;
use core_model::ids::{AnyId, DestId, EventId, LaneId, SeqId, StepRowId};
use core_model::lane::{InputChannels, LaneInput, QuantizeSpec};
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::placement::MIDI_ON_AUDIO;
use core_model::query::flatten;
use core_model::rules::validate;
use core_model::selection::ViewFilter;
use core_model::time::Tick;
use std::sync::Arc;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
/// A sixteenth.
const S16: i64 = Q / 4;
const S: SeqId = SeqId(0);
const L: LaneId = LaneId(0);

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

fn try_edit(d: &Document, c: PatternCmd) -> Result<Applied, String> {
    apply(d, &Command::Pattern(c)).map_err(|e| e.to_string())
}

fn edit(d: &Document, c: PatternCmd) -> Document {
    try_edit(d, c).unwrap().doc
}

/// `c` is refused with `words`.
fn refused(d: &Document, c: PatternCmd, words: &str) {
    let said = try_edit(d, c).unwrap_err();
    assert!(said.contains(words), "{said}");
}

fn song() -> Document {
    let new = SequenceCmd::New { name: "S".into() };
    run(&Document::new(), Command::Sequence(new))
}

fn create(d: &Document, tick: i64, length: i64) -> Applied {
    let c = PatternCmd::Create {
        seq: S,
        lane: L,
        tick: Tick(tick),
        length: Tick(length),
        name: Some(" Beat ".into()),
    };
    try_edit(d, c).unwrap()
}

fn drum_lane(d: &Document) -> Document {
    let mark = DrumCmd::MarkDrumLane {
        seq: S,
        lane: L,
        drum: true,
    };
    run(d, Command::Drum(mark))
}

fn drum_row(d: &Document, name: &str, note: u8, dest: Option<DestId>) -> Document {
    let add = DrumCmd::AddRow {
        seq: S,
        lane: L,
        name: name.into(),
        note,
        dest,
    };
    run(d, Command::Drum(add))
}

fn drum_rows(d: &Document) -> Vec<(String, u8, Option<DestId>)> {
    let lane = d.lane(S, L).unwrap();
    let rows = lane.drum.iter().flat_map(|l| &l.rows);
    rows.map(|r| (r.name.clone(), r.note, r.dest)).collect()
}

fn add_dest(d: &Document, name: &str) -> Document {
    let add = RoutingCmd::AddDestination {
        name: name.into(),
        default_patch: None,
        kind: DestKind::MidiEndpoint {
            endpoint_ref: name.into(),
            group: 0,
            channel: 3,
        },
    };
    run(d, Command::Routing(add))
}

fn events(d: &Document) -> Vec<Event> {
    let take = d.lane(S, L).unwrap().active().unwrap();
    take.events.values().cloned().collect()
}

/// The song's first region.
fn region(d: &Document) -> EventId {
    let mut all = events(d).into_iter();
    all.find(|e| matches!(e.body, EventBody::MidiRegion { .. }))
        .unwrap()
        .id
}

fn pattern(d: &Document) -> StepPattern {
    let (e, _) = d.event(region(d)).unwrap();
    (**e.pattern().unwrap()).clone()
}

fn first(d: &Document) -> StepRow {
    pattern(d).rows[0].clone()
}

/// `x` a new hit, `.` off.
fn steps(s: &str) -> Vec<Step> {
    let velocity = |c| if c == 'x' { NEW_HIT } else { 0 };
    s.chars()
        .map(|c| Step {
            velocity: velocity(c),
            repeats: 1,
        })
        .collect()
}

fn row(note: u8, size: StepSize, s: &str) -> StepRow {
    StepRow {
        id: StepRowId(u64::from(note)),
        name: format!("Row {note}"),
        note,
        dest: None,
        mute: false,
        size,
        hit_len: 50,
        steps: steps(s),
    }
}

fn shown(row: &StepRow) -> String {
    let c = |s: &Step| if s.velocity > 0 { 'x' } else { '.' };
    row.steps.iter().map(c).collect()
}

fn with_pattern(tick: i64, length: i64, rows: Vec<StepRow>) -> EventSpec {
    let pattern = StepPattern {
        phase: Tick(0),
        swing: 50,
        rows,
    };
    let body = EventBody::MidiRegion {
        length: Tick(length),
        name: Some("Beat".into()),
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: Some(Arc::new(pattern)),
    };
    EventSpec::new(Tick(tick), body)
}

fn insert_on(d: &Document, seq: u64, events: Vec<EventSpec>) -> Document {
    let insert = EventCmd::Insert {
        seq: SeqId(seq),
        lane: LaneId(seq),
        events,
    };
    run(d, Command::Event(insert))
}

/// A song with one bar of these rows.
fn with(rows: Vec<StepRow>) -> Document {
    insert_on(&song(), 0, vec![with_pattern(0, BAR, rows)])
}

fn with_steps(steps: Vec<Step>) -> Document {
    with(vec![StepRow {
        steps,
        ..row(36, StepSize::Sixteenth, "")
    }])
}

fn note(tick: i64, pitch: u8, velocity: u16, length: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, velocity, Tick(length)))
}

/// `d` with a region `[tick, tick + length)` that owns `events`.
fn notes_region(d: &Document, tick: i64, length: i64, events: Vec<EventSpec>) -> Document {
    let insert = RegionCmd::Insert {
        seq: S,
        lane: L,
        tick: Tick(tick),
        length: Tick(length),
        name: Some("Notes".into()),
        events,
    };
    run(d, Command::Region(insert))
}

fn to_notes(d: &Document) -> Applied {
    let regions = vec![region(d)];
    try_edit(d, PatternCmd::ToNotes { regions }).unwrap()
}

fn from_notes(d: &Document) -> Applied {
    let region = region(d);
    try_edit(d, PatternCmd::FromNotes { region }).unwrap()
}

/// All that is heard of each note, in a fixed order.
fn heard(d: &Document) -> Vec<String> {
    let mut out: Vec<_> = flatten(d, S, None, &ViewFilter::default())
        .unwrap()
        .map(|r| {
            let EventBody::Note { pitch, .. } = r.body else {
                panic!("{:?}", r.body);
            };
            let route = (r.dest, r.group_channel, r.own_route);
            let text = format!("{} {} {:?} {:?}", r.tick.0, r.seconds, route, r.body);
            ((r.tick, pitch, r.dest), text)
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, text)| text).collect()
}

/// `(tick, pitch)` of what plays.
fn starts(d: &Document) -> Vec<(i64, u8)> {
    let mut out: Vec<_> = flatten(d, S, None, &ViewFilter::default())
        .unwrap()
        .map(|r| match r.body {
            EventBody::Note { pitch, .. } => (r.tick.0, pitch),
            other => panic!("{other:?}"),
        })
        .collect();
    out.sort_unstable();
    out
}

// ---- Create ----

#[test]
fn a_new_pattern_copies_the_drum_rows() {
    let d = drum_lane(&add_dest(&song(), "Kit"));
    let d = drum_row(&d, "Boom", 40, None);
    let d = drum_row(&d, "Tick", 30, Some(DestId(0)));
    let a = create(&d, BAR, 2 * BAR);
    assert_eq!(a.report.warnings, [""; 0]);
    let id = region(&a.doc);
    assert_eq!(a.report.created, [AnyId::Event(id)]);
    let (e, _) = a.doc.event(id).unwrap();
    assert_eq!(e.tick, Tick(BAR));
    let EventBody::MidiRegion { length, name, .. } = &e.body else {
        panic!("{e:?}");
    };
    assert_eq!((length.0, name.as_deref()), (2 * BAR, Some("Beat")));
    let p = pattern(&a.doc);
    assert_eq!((p.phase, p.swing), (Tick(0), 50));
    let rows = p.rows.iter();
    let named: Vec<_> = rows.map(|r| (r.name.clone(), r.note, r.dest)).collect();
    assert_eq!(named, drum_rows(&d));
    assert_eq!(named.len(), 2);
    for r in &p.rows {
        assert_eq!(r.size, StepSize::Sixteenth);
        assert_eq!(r.steps, steps(&".".repeat(16)));
        assert_eq!((r.hit_len, r.mute), (50, false));
    }
    assert_ne!(p.rows[0].id, p.rows[1].id);
    assert_eq!(validate(&a.doc), [""; 0]);
}

#[test]
fn without_drum_rows_it_gets_kick_snare_hat() {
    let kit = [(36, "Kick"), (38, "Snare"), (42, "Closed Hi-Hat")];
    // A drum track without rows is the same.
    for d in [song(), drum_lane(&song())] {
        let p = pattern(&create(&d, 0, BAR).doc);
        let rows: Vec<_> = p.rows.iter().map(|r| (r.note, r.name.as_str())).collect();
        assert_eq!(rows, kit);
    }
}

#[test]
fn a_pattern_goes_on_top_of_another_region() {
    let d = notes_region(&song(), 0, BAR, vec![note(0, 60, 100, Q)]);
    let before = events(&d);
    let a = create(&d, 0, BAR);
    let after = events(&a.doc);
    assert_eq!(after.len(), 3);
    assert!(before.iter().all(|e| after.contains(e)));
    assert_eq!(starts(&a.doc), [(0, 60)]);
}

#[test]
fn with_33_drum_rows_the_first_32_come() {
    let mut d = drum_lane(&song());
    for n in 0..33 {
        d = drum_row(&d, &format!("R{n}"), 90 - n, None);
    }
    let a = create(&d, 0, BAR);
    assert_eq!(FIRST_ROWS_ONLY, "Only the first 32 rows were copied");
    assert_eq!(a.report.warnings, [FIRST_ROWS_ONLY]);
    let notes: Vec<u8> = pattern(&a.doc).rows.iter().map(|r| r.note).collect();
    assert_eq!(notes, (59..=90).rev().collect::<Vec<u8>>());
}

/// Replacing a destination can leave two drum rows for one note.
#[test]
fn a_drum_row_that_is_there_twice_comes_once() {
    let d = drum_lane(&add_dest(&add_dest(&song(), "A"), "B"));
    let d = drum_row(&d, "First", 36, Some(DestId(0)));
    let d = drum_row(&d, "Second", 36, Some(DestId(1)));
    let replace = RoutingCmd::RemoveDestination {
        dest: DestId(0),
        replacement: Some(DestId(1)),
    };
    let d = run(&d, Command::Routing(replace));
    assert_eq!(drum_rows(&d).len(), 2);
    let a = create(&d, 0, BAR);
    let rows = pattern(&a.doc).rows;
    let rows: Vec<_> = rows.iter().map(|r| (&*r.name, r.dest)).collect();
    assert_eq!(rows, [("First", Some(DestId(1)))]);
    assert_eq!(a.report.warnings, [""; 0]);
}

#[test]
fn an_audio_track_refuses_a_pattern() {
    let input = LaneCmd::SetInput {
        seq: S,
        lane: L,
        input: Some(LaneInput::Audio {
            channels: InputChannels::Mono(0),
            return_of: None,
        }),
    };
    let d = run(&song(), Command::Lane(input));
    let c = PatternCmd::Create {
        seq: S,
        lane: L,
        tick: Tick(0),
        length: Tick(BAR),
        name: None,
    };
    refused(&d, c, MIDI_ON_AUDIO);
}

// ---- Rows and steps ----

#[test]
fn steps_change_and_the_rest_stay() {
    let d = with(vec![
        row(36, StepSize::Sixteenth, "x..."),
        row(38, StepSize::Eighth, "xx"),
    ]);
    let loud = Step {
        velocity: 60_000,
        repeats: 3,
    };
    let set = |i, step| PatternCmd::SetSteps {
        region: region(&d),
        row: StepRowId(36),
        steps: vec![(i, step), (0, Step { ..steps(".")[0] })],
    };
    let after = pattern(&edit(&d, set(2, loud)));
    assert_eq!(after.rows[0].steps[2], loud);
    assert_eq!(shown(&after.rows[0]), "..x.");
    assert_eq!(after.rows[1], pattern(&d).rows[1]);
    refused(&d, set(4, loud), "pattern.step");
    let wild = Step {
        velocity: 1,
        repeats: 9,
    };
    refused(&d, set(2, wild), "pattern.repeats");
}

fn set_row(d: &Document, row: u64, change: RowChange) -> PatternCmd {
    PatternCmd::SetRow {
        region: region(d),
        row: StepRowId(row),
        change,
    }
}

#[test]
fn a_shorter_row_comes_back_with_undo() {
    let d = with(vec![row(36, StepSize::Sixteenth, "x.x.x.x.xx.xx.xx")]);
    let mut h = History::new(d.clone());
    let short = RowChange {
        steps: Some(4),
        ..RowChange::default()
    };
    let cmd = Command::Pattern(set_row(&d, 36, short));
    h.execute(&cmd, &ViewFilter::default()).unwrap();
    assert_eq!(shown(&first(h.doc())), "x.x.");
    assert_eq!(h.undo_label(), Some("Change Row"));
    h.undo().unwrap();
    assert_eq!(first(h.doc()), first(&d));
}

#[test]
fn row_settings_change_alone() {
    let d = with(vec![
        row(36, StepSize::Sixteenth, "xx"),
        row(38, StepSize::Eighth, "x"),
    ]);
    let set = |change| edit(&d, set_row(&d, 36, change));
    let none = RowChange::default;
    let was = first(&d);
    assert_eq!(first(&set(none())), was);
    let longer = RowChange {
        steps: Some(5),
        ..none()
    };
    assert_eq!(first(&set(longer)).steps, steps("xx..."));
    let all = RowChange {
        name: Some("Boom".into()),
        note: Some(40),
        steps: None,
        size: Some(StepSize::QuarterT),
        hit_len: Some(80),
        mute: Some(true),
    };
    let expected = StepRow {
        name: "Boom".into(),
        note: 40,
        size: StepSize::QuarterT,
        hit_len: 80,
        mute: true,
        ..was
    };
    assert_eq!(first(&set(all)), expected);
    let bad = |change, words: &str| refused(&d, set_row(&d, 36, change), words);
    for n in [0, 65] {
        let change = RowChange {
            steps: Some(n),
            ..none()
        };
        bad(change, "pattern.steps");
    }
    let taken = RowChange {
        note: Some(38),
        ..none()
    };
    bad(taken, "a row for that note and destination exists");
}

fn row_notes(d: &Document) -> Vec<u8> {
    pattern(d).rows.iter().map(|r| r.note).collect()
}

fn add_row(d: &Document, note: u8) -> PatternCmd {
    PatternCmd::AddRow {
        region: region(d),
        note,
        name: "New".into(),
    }
}

#[test]
fn rows_are_added_up_to_32() {
    let mut d = with(vec![row(0, StepSize::Eighth, "x")]);
    refused(&d, add_row(&d, 0), "a row for that note");
    for n in 1..32 {
        d = edit(&d, add_row(&d, n));
    }
    let last = pattern(&d).rows[31].clone();
    assert_eq!(
        (last.name.as_str(), last.note, last.dest),
        ("New", 31, None)
    );
    assert_eq!(last.steps, steps(&".".repeat(16)));
    assert_eq!(validate(&d), [""; 0]);
    assert_eq!(TOO_MANY_ROWS, "A pattern has at most 32 rows");
    refused(&d, add_row(&d, 32), TOO_MANY_ROWS);
}

#[test]
fn a_new_row_is_reported() {
    let d = with(vec![row(36, StepSize::Eighth, "x")]);
    let a = try_edit(&d, add_row(&d, 40)).unwrap();
    let created: Vec<_> = a.report.created.iter().map(AnyId::to_string).collect();
    assert_eq!(created, [pattern(&a.doc).rows[1].id.to_string()]);
}

#[test]
fn rows_move_and_go_but_one_stays() {
    let d = with([36, 38, 42].map(|n| row(n, StepSize::Eighth, "x")).into());
    let to = |row, to| PatternCmd::MoveRow {
        region: region(&d),
        row: StepRowId(row),
        to,
    };
    assert_eq!(row_notes(&edit(&d, to(42, 0))), [42, 36, 38]);
    assert_eq!(row_notes(&edit(&d, to(36, 1))), [38, 36, 42]);
    assert_eq!(row_notes(&edit(&d, to(36, 99))), [38, 42, 36]);
    let remove = |row| PatternCmd::RemoveRow {
        region: region(&d),
        row: StepRowId(row),
    };
    refused(&d, remove(7), "This row is no longer in the pattern");
    let d2 = edit(&edit(&d, remove(38)), remove(36));
    assert_eq!(row_notes(&d2), [42]);
    assert_eq!(NEEDS_ONE_ROW, "A pattern needs one row");
    refused(&d2, remove(42), NEEDS_ONE_ROW);
}

#[test]
fn spread_keeps_velocities() {
    let mut old = steps("xx......");
    old[0].velocity = 80 << 9;
    old[1].velocity = 60 << 9;
    let d = with_steps(old);
    let spread = |hits| {
        let c = PatternCmd::Spread {
            region: region(&d),
            row: StepRowId(36),
            hits,
        };
        let row = first(&edit(&d, c));
        row.steps
            .iter()
            .map(|s| s.velocity >> 9)
            .collect::<Vec<_>>()
    };
    assert_eq!(spread(3), [80, 0, 0, 100, 0, 0, 100, 0]);
    assert_eq!(spread(0), [0; 8]);
    assert_eq!(spread(255), [80, 60, 100, 100, 100, 100, 100, 100]);
}

#[test]
fn turn_wraps() {
    let d = with_steps(steps("x..x"));
    let turn = |by| {
        let c = PatternCmd::Turn {
            region: region(&d),
            row: StepRowId(36),
            by,
        };
        shown(&first(&edit(&d, c)))
    };
    assert_eq!(turn(1), "xx..");
    assert_eq!(turn(-1), "..xx");
    assert_eq!(turn(4), "x..x");
    assert_eq!(turn(i32::MIN), "x..x");
}

#[test]
fn swing_has_limits() {
    let d = with(vec![row(36, StepSize::Sixteenth, "xx")]);
    let swing = |swing| PatternCmd::SetSwing {
        region: region(&d),
        swing,
    };
    assert_eq!(pattern(&edit(&d, swing(75))).swing, 75);
    refused(&d, swing(49), "pattern.swing");
    refused(&d, swing(76), "pattern.swing");
}

#[test]
fn only_a_pattern_has_steps() {
    let d = notes_region(&song(), 0, BAR, vec![note(0, 60, 100, Q)]);
    assert_eq!(NOT_A_PATTERN, "This is not a pattern");
    refused(&d, add_row(&d, 1), NOT_A_PATTERN);
    let regions = vec![region(&d)];
    refused(&d, PatternCmd::ToNotes { regions }, NOT_A_PATTERN);
    let regions = vec![];
    refused(&d, PatternCmd::ToNotes { regions }, "no regions");
}

#[test]
fn each_command_has_its_undo_name() {
    let (region, row) = (EventId(0), StepRowId(0));
    let names = [
        PatternCmd::Create {
            seq: S,
            lane: L,
            tick: Tick(0),
            length: Tick(1),
            name: None,
        },
        PatternCmd::SetSteps {
            region,
            row,
            steps: vec![],
        },
        PatternCmd::SetRow {
            region,
            row,
            change: RowChange::default(),
        },
        PatternCmd::AddRow {
            region,
            note: 0,
            name: String::new(),
        },
        PatternCmd::RemoveRow { region, row },
        PatternCmd::MoveRow { region, row, to: 0 },
        PatternCmd::Spread {
            region,
            row,
            hits: 0,
        },
        PatternCmd::Turn { region, row, by: 0 },
        PatternCmd::SetSwing { region, swing: 50 },
        PatternCmd::ToNotes { regions: vec![] },
        PatternCmd::FromNotes { region },
    ]
    .map(|c| Command::Pattern(c).name());
    let expected = [
        "Create Pattern",
        "Change Steps",
        "Change Row",
        "Add Row",
        "Remove Row",
        "Move Row",
        "Spread Hits",
        "Turn Row",
        "Change Swing",
        "Convert to Notes",
        "Make Pattern",
    ];
    assert_eq!(names, expected);
}

// ---- Convert to Notes ----

/// A small fixed sequence of numbers (SplitMix64).
struct Dice(u64);

impl Dice {
    /// 0 to `n` - 1.
    fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.roll(n) == 0
    }

    /// `from` to `to`.
    fn ticks(&mut self, from: i64, to: i64) -> i64 {
        from + self.roll((to - from + 1) as u64) as i64
    }

    fn row(&mut self, note: u8) -> StepRow {
        let n = 1 + self.roll(9);
        let steps = (0..n).map(|_| Step {
            velocity: if self.one_in(2) {
                0
            } else {
                1 + self.roll(65_535) as u16
            },
            repeats: if self.one_in(4) {
                1 + self.roll(8) as u8
            } else {
                1
            },
        });
        StepRow {
            steps: steps.collect(),
            size: StepSize::ALL[self.roll(8) as usize],
            dest: self.one_in(3).then(|| DestId(self.roll(2))),
            mute: self.one_in(4),
            hit_len: 1 + self.roll(100) as u8,
            ..row(note, StepSize::Quarter, "")
        }
    }

    /// A pattern at `tick`, its left edge cut by any number of ticks.
    fn pattern(&mut self, tick: i64) -> EventSpec {
        let rows = (0..1 + self.roll(3)).map(|i| self.row(36 + i as u8));
        let rows = rows.collect();
        let length = self.ticks(1, 2 * BAR);
        let mut spec = with_pattern(tick, length, rows);
        spec.mute = self.one_in(10);
        if let EventBody::MidiRegion {
            loop_count,
            pattern: Some(p),
            ..
        } = &mut spec.body
        {
            *loop_count = match self.roll(3) {
                0 => LoopCount::Count(1),
                1 => LoopCount::Count(2 + self.roll(3) as u32),
                _ => LoopCount::Fill,
            };
            let p = Arc::make_mut(p);
            p.swing = 50 + self.roll(26) as u8;
            p.phase = Tick(if self.one_in(2) {
                0
            } else {
                self.ticks(-BAR, 3 * BAR)
            });
        }
        spec
    }

    /// A song whose sequence 1 holds two patterns, played by a reference
    /// or two in sequence 0. Also the patterns.
    fn song(&mut self) -> (Document, Vec<EventId>) {
        let new = SequenceCmd::New { name: "Sub".into() };
        let d = run(&song(), Command::Sequence(new));
        let mut d = add_dest(&add_dest(&d, "A"), "B");
        let (seq, lane) = (SeqId(1), LaneId(1));
        let mut lane_cmds = Vec::new();
        if self.one_in(2) {
            let dest = Some(DestId(self.roll(2)));
            lane_cmds.push(LaneCmd::SetDest { seq, lane, dest });
        }
        if self.one_in(3) {
            let shift = Tick(self.ticks(-500, 500));
            lane_cmds.push(LaneCmd::SetPlayShift { seq, lane, shift });
        }
        if self.one_in(3) {
            lane_cmds.push(LaneCmd::SetLength {
                seq,
                lane,
                length: Some(Tick(self.ticks(Q, 4 * BAR))),
                looped: self.one_in(2),
                locked: false,
            });
        }
        for c in lane_cmds {
            d = run(&d, Command::Lane(c));
        }
        if self.one_in(3) {
            let drum = true;
            let mark = DrumCmd::MarkDrumLane { seq, lane, drum };
            d = run(&d, Command::Drum(mark));
        }
        let a = self.pattern(0);
        let second = self.ticks(0, 4 * BAR);
        let b = self.pattern(second);
        d = insert_on(&d, 1, vec![a, b]);
        let take = d.lane(seq, lane).unwrap().active().unwrap();
        let ids = take.events.values().map(|e| e.id).collect();
        for _ in 0..1 + self.roll(2) {
            let insert = ReferenceCmd::Insert {
                seq: S,
                lane: L,
                tick: Tick(self.ticks(0, 2 * BAR)),
                target: seq,
                length: self.one_in(2).then(|| Tick(self.ticks(1, 5 * BAR))),
                loop_count: LoopCount::Count(1 + self.roll(3) as u32),
                transpose: self.ticks(-12, 12) as i8,
            };
            d = run(&d, Command::Reference(insert));
        }
        (d, ids)
    }
}

/// Name, mute, loop and pattern of region `id`.
fn kept(d: &Document, id: EventId) -> (bool, EventBody) {
    let mut e = d.event(id).unwrap().0.clone();
    if let EventBody::MidiRegion { pattern, .. } = &mut e.body {
        *pattern = None;
    }
    (e.mute, e.body)
}

#[test]
fn convert_sounds_the_same() {
    let mut dice = Dice(6);
    let mut played = 0;
    for case in 0..600 {
        let (d, mut regions) = dice.song();
        if dice.one_in(3) {
            regions.pop();
        }
        let before = heard(&d);
        played += before.len();
        let c = PatternCmd::ToNotes {
            regions: regions.clone(),
        };
        let a = try_edit(&d, c).unwrap();
        assert_eq!(heard(&a.doc), before, "case {case}");
        assert_eq!(a.report.warnings, [""; 0]);
        assert_eq!(validate(&a.doc), [""; 0], "case {case}");
        for id in regions {
            assert!(a.doc.event(id).unwrap().0.pattern().is_none());
            assert_eq!(kept(&a.doc, id), kept(&d, id));
        }
    }
    // The cases are not all silent.
    assert!(played > 10_000, "{played}");
}

#[test]
fn converted_rows_become_notes_of_the_region() {
    let mut quiet = row(38, StepSize::Quarter, ".x..");
    quiet.mute = true;
    quiet.dest = Some(DestId(0));
    let rows = vec![row(36, StepSize::Quarter, "x..."), quiet];
    let d = drum_lane(&add_dest(&song(), "Kit"));
    let d = insert_on(&d, 0, vec![with_pattern(BAR, BAR, rows)]);
    let id = region(&d);
    let mut h = History::new(d.clone());
    let cmd = Command::Pattern(PatternCmd::ToNotes { regions: vec![id] });
    h.execute(&cmd, &ViewFilter::default()).unwrap();
    let all = events(h.doc());
    let notes: Vec<_> = all.iter().filter(|e| e.id != id).collect();
    let as_note = |e: &Event| (e.tick.0, e.dest, e.mute, e.region, e.body.clone());
    let half = Tick(Q / 2);
    assert_eq!(
        notes.iter().map(|e| as_note(e)).collect::<Vec<_>>(),
        [
            (
                BAR,
                None,
                false,
                Some(id),
                EventBody::note(36, NEW_HIT, half)
            ),
            (
                BAR + Q,
                Some(DestId(0)),
                true,
                Some(id),
                EventBody::note(38, NEW_HIT, half)
            ),
        ]
    );
    // The track's drum rows show them.
    let named = |name: &str, note, dest| (name.to_owned(), note, dest);
    assert_eq!(
        drum_rows(h.doc()),
        [
            named("Row 36", 36, None),
            named("Row 38", 38, Some(DestId(0)))
        ]
    );
    // One that was there keeps its name.
    let there = drum_row(&d, "Mine", 36, None);
    let made = edit(&there, PatternCmd::ToNotes { regions: vec![id] });
    assert_eq!(drum_rows(&made)[0], named("Mine", 36, None));
    h.undo().unwrap();
    assert_eq!(events(h.doc()), events(&d));
    assert_eq!(drum_rows(h.doc()), []);
}

#[test]
fn a_pattern_on_another_take_converts_there() {
    let d = with(vec![row(36, StepSize::Quarter, "x")]);
    let (id, take) = (region(&d), d.lane(S, L).unwrap().active_take);
    let add = LaneCmd::AddTake {
        seq: S,
        lane: L,
        name: "Take 2".into(),
    };
    let d = run(&d, Command::Lane(add));
    assert_ne!(d.lane(S, L).unwrap().active_take, take);
    let d = edit(&d, PatternCmd::ToNotes { regions: vec![id] });
    assert_eq!(d.lane(S, L).unwrap().take(take).unwrap().events.len(), 5);
    let d = edit(&d, PatternCmd::FromNotes { region: id });
    assert_eq!(d.lane(S, L).unwrap().take(take).unwrap().events.len(), 1);
}

fn quantize(d: &Document, grid: i64) -> Document {
    let quantize = LaneCmd::SetPlayQuantize {
        seq: S,
        lane: L,
        quantize: Some(QuantizeSpec::grid(Tick(grid), 100)),
    };
    run(d, Command::Lane(quantize))
}

#[test]
fn convert_says_when_track_quantize_applies() {
    let warnings = |d: &Document| to_notes(&quantize(d, Q)).report.warnings;
    let one = |s| with(vec![row(36, StepSize::Sixteenth, s)]);
    assert_eq!(
        QUANTIZE_APPLIES,
        "This track's play quantize now moves these notes"
    );
    assert_eq!(warnings(&one(".x..")), [QUANTIZE_APPLIES]);
    // Without a hit off its grid there is nothing to say.
    assert_eq!(warnings(&one("....")), [""; 0]);
    assert_eq!(warnings(&one("x...")), [""; 0]);
    let mut muted = row(36, StepSize::Sixteenth, ".x..");
    muted.mute = true;
    assert_eq!(warnings(&with(vec![muted])), [""; 0]);
}

/// A region of five sixteenths is off a grid of quarters from its second
/// pass, whether the region loops or the track does.
#[test]
fn quantize_counts_in_later_loops_too() {
    let rows = vec![row(36, StepSize::Sixteenth, "x....")];
    let d = insert_on(&song(), 0, vec![with_pattern(0, 5 * S16, rows)]);
    let looped = RegionCmd::SetLoop {
        regions: vec![region(&d)],
        loop_count: LoopCount::Count(2),
    };
    let track = LaneCmd::SetLength {
        seq: S,
        lane: L,
        length: Some(Tick(5 * S16)),
        looped: true,
        locked: false,
    };
    let warnings = |d: &Document| to_notes(&quantize(d, Q)).report.warnings;
    assert_eq!(warnings(&d), [""; 0]);
    let region_loop = run(&d, Command::Region(looped));
    assert_eq!(warnings(&region_loop), [QUANTIZE_APPLIES]);
    // As long as one bar, the song plays the track's loop four times.
    let track_loop = run(&d, Command::Lane(track));
    assert_eq!(warnings(&track_loop), [QUANTIZE_APPLIES]);
}

/// 160 bars of sixteenths: 2,560 steps.
#[test]
fn an_edit_past_20_000_hits_is_refused() {
    let rows = vec![row(36, StepSize::Sixteenth, "x")];
    let d = insert_on(&song(), 0, vec![with_pattern(0, 160 * BAR, rows)]);
    let repeats = |repeats| PatternCmd::SetSteps {
        region: region(&d),
        row: StepRowId(36),
        steps: vec![(
            0,
            Step {
                velocity: NEW_HIT,
                repeats,
            },
        )],
    };
    refused(&d, repeats(8), "more than 20,000 notes");
    let d = edit(&d, repeats(7));
    let a = to_notes(&d);
    assert_eq!(events(&a.doc).len(), 17_921);
    assert_eq!(heard(&a.doc), heard(&d));
}

// ---- Make Pattern ----

#[test]
fn notes_to_pattern_and_back() {
    let mut all = vec![note(0, 36, NEW_HIT, S16), note(30_720, 36, NEW_HIT, S16)];
    all.extend((0..16).map(|i| note(i * 7_680, 42, 50 << 9, S16 / 4)));
    let d = notes_region(&drum_lane(&song()), 0, 2 * BAR, all);
    let looped = RegionCmd::SetLoop {
        regions: vec![region(&d)],
        loop_count: LoopCount::Count(2),
    };
    let d = run(&d, Command::Region(looped));
    let mut h = History::new(d.clone());
    let id = region(&d);
    let cmd = Command::Pattern(PatternCmd::FromNotes { region: id });
    let report = h.execute(&cmd, &ViewFilter::default()).unwrap();
    assert_eq!(report.warnings, [""; 0]);
    let made = h.doc().clone();
    // Only the region is left, as it was but for its pattern.
    assert_eq!(events(&made).len(), 1);
    assert_eq!(kept(&made, id), kept(&d, id));
    let p = pattern(&made);
    assert_eq!((p.phase, p.swing), (Tick(0), 50));
    // The kick plays in the first bar only; the hat repeats in each.
    let rows: Vec<_> = p
        .rows
        .iter()
        .map(|r| (r.name.as_str(), r.note, r.size, r.steps.len(), r.hit_len))
        .collect();
    assert_eq!(
        rows,
        [
            ("C2", 36, StepSize::Sixteenth, 32, 100),
            ("F#2", 42, StepSize::Sixteenth, 16, 25),
        ]
    );
    assert_eq!(p.rows[1].steps[2].velocity, 50 << 9);
    // Lengths and velocities fit here, so all of it sounds the same.
    assert_eq!(heard(&made), heard(&d));
    assert_eq!(heard(&to_notes(&made).doc), heard(&d));
    assert_eq!(validate(&made), [""; 0]);
    h.undo().unwrap();
    assert_eq!(events(h.doc()), events(&d));
}

#[test]
fn rows_follow_the_drum_rows_and_destinations() {
    let d = drum_lane(&add_dest(&song(), "Kit"));
    let d = drum_row(&d, "Top", 50, None);
    let mut own = note(0, 36, 100, S16);
    own.dest = Some(DestId(0));
    let all = vec![note(0, 36, 100, S16), own, note(S16, 50, 100, S16)];
    let d = from_notes(&notes_region(&d, 0, BAR, all)).doc;
    let rows = pattern(&d).rows;
    let rows: Vec<_> = rows.iter().map(|r| (&*r.name, r.note, r.dest)).collect();
    let kit = Some(DestId(0));
    assert_eq!(rows, [("Top", 50, None), ("C2", 36, None), ("C2", 36, kit)]);
}

#[test]
fn each_row_takes_the_size_that_fits() {
    let sizes = [
        StepSize::Sixteenth,
        StepSize::SixteenthT,
        StepSize::ThirtySecond,
        StepSize::ThirtySecondT,
    ];
    // One bar from an odd place: steps count from the region's start.
    let from = BAR + 777;
    let mut all = Vec::new();
    for (i, size) in sizes.iter().enumerate() {
        let t = size.ticks();
        all.extend([1, 5].map(|k| note(from + k * t, 60 + i as u8, 100, t / 2)));
    }
    let d = notes_region(&song(), from, BAR, all);
    let a = from_notes(&d);
    assert_eq!(a.report.warnings, [""; 0]);
    let made: Vec<_> = pattern(&a.doc).rows.iter().map(|r| r.size).collect();
    assert_eq!(made, sizes);
    assert_eq!(heard(&a.doc), heard(&d));
}

#[test]
fn make_pattern_says_what_moved() {
    let late = |by| [0, S16, 2 * S16 + by, 3 * S16].map(|t| note(t, 36, 100, S16));
    let a = from_notes(&notes_region(&song(), 0, BAR, late(100).into()));
    assert_eq!(a.report.warnings, ["1 hit moved onto a step"]);
    let played = [0, S16, 2 * S16, 3 * S16].map(|t| (t, 36));
    assert_eq!(starts(&a.doc), played);

    let two = [100, S16 + 100].map(|t| note(t, 36, 100, S16));
    let a = from_notes(&notes_region(&song(), 0, BAR, two.into()));
    assert_eq!(a.report.warnings, ["2 hits moved onto steps"]);

    // The louder one, though it comes second and has to move.
    let shared = vec![note(0, 36, 100, S16), note(9, 36, 200, S16)];
    let a = from_notes(&notes_region(&song(), 0, BAR, shared));
    assert_eq!(
        a.report.warnings,
        [
            "1 hit moved onto a step",
            "2 notes shared a step; the louder one was kept"
        ]
    );
    assert_eq!(first(&a.doc).steps[0].velocity, 200);

    let shared = [0, 0, 0, S16, S16].map(|t| note(t, 36, 100, S16));
    let a = from_notes(&notes_region(&song(), 0, BAR, shared.into()));
    assert_eq!(
        a.report.warnings,
        ["5 notes shared 2 steps; the loudest ones were kept"]
    );
}

#[test]
fn a_late_last_note_stays_in_the_region() {
    let d = notes_region(&song(), 0, BAR, vec![note(BAR - 10, 36, 100, 10)]);
    let a = from_notes(&d);
    // Its length, 10 ticks, becomes the least a step has: 1 %.
    assert_eq!(
        a.report.warnings,
        ["1 hit moved onto a step", "1 note changed length"]
    );
    assert_eq!(starts(&a.doc), [(BAR - S16, 36)]);
}

/// What Make Pattern says of a bar with these notes.
fn said(notes: Vec<EventSpec>) -> Vec<String> {
    from_notes(&notes_region(&song(), 0, BAR, notes))
        .report
        .warnings
}

#[test]
fn make_pattern_says_when_lengths_change() {
    let hit = |step: i64, length| note(step * S16, 36, 100, length);
    // Any share of a step up to the whole is only rounded.
    for length in [39, 384, 1_000, 1_919, 3_839, S16] {
        assert_eq!(said(vec![hit(0, length), hit(1, length)]), [""; 0]);
    }
    assert_eq!(said(vec![hit(0, BAR)]), ["1 note changed length"]);
    // The row takes the middle length, here a tenth of a step.
    let mixed = [384, 384, S16, S16 / 2, 384];
    let mixed = (0..).zip(mixed).map(|(i, l)| hit(i, l)).collect();
    let a = from_notes(&notes_region(&song(), 0, BAR, mixed));
    assert_eq!(a.report.warnings, ["2 notes changed length"]);
    assert_eq!(first(&a.doc).hit_len, 10);
    // What the region's end cut is not heard, and not counted.
    assert_eq!(said(vec![hit(15, BAR)]), [""; 0]);
    // A note that gave way in its step is said by that.
    let shared = vec![hit(0, S16), note(0, 36, 90, BAR)];
    assert_eq!(
        said(shared),
        ["2 notes shared a step; the louder one was kept"]
    );
}

#[test]
fn make_pattern_says_when_release_velocities_go() {
    let hit = |step: i64, release| {
        let mut n = note(step * S16, 36, 100, S16);
        if let EventBody::Note {
            release_velocity, ..
        } = &mut n.body
        {
            *release_velocity = release;
        }
        n
    };
    let lost = "1 note lost its release velocity";
    assert_eq!(said(vec![hit(0, 40_000), hit(1, 0)]), [lost]);
    let lost = "2 notes lost their release velocity";
    assert_eq!(said(vec![hit(0, 1), hit(1, 2)]), [lost]);
}

#[test]
fn make_pattern_says_what_plays_at_another_time() {
    let notes = [0, S16, Q, Q + S16].map(|t| note(t, 36, 100, S16));
    let d = notes_region(&song(), 0, BAR, notes.into());
    let warnings = |grid| from_notes(&quantize(&d, grid)).report.warnings;
    assert_eq!(
        warnings(Q),
        ["2 notes play at another time without play quantize"]
    );
    assert_eq!(warnings(S16), [""; 0]);
    // Played late, and heard on the steps before and after.
    let late = [90, S16 + 100].map(|t| note(t, 36, 100, S16));
    let d = quantize(&notes_region(&song(), 0, BAR, late.into()), S16);
    let a = from_notes(&d);
    assert_eq!(a.report.warnings, ["2 hits moved onto steps"]);
    assert_eq!(starts(&a.doc), starts(&d));
    // Heard on a quarter, and now on the sixteenth it is on.
    let one = vec![note(S16, 36, 100, S16)];
    let d = quantize(&notes_region(&song(), 0, BAR, one), Q);
    assert_eq!(
        from_notes(&d).report.warnings,
        ["1 note plays at another time without play quantize"]
    );
    // On the quantize's grid of 1/8 triplets, so it left the first one
    // alone: only the step moves it.
    let triplet = Q / 3;
    let notes = [triplet, Q / 8, Q / 8 * 5].map(|t| note(t, 36, 100, Q / 16));
    let d = quantize(&notes_region(&song(), 0, BAR, notes.into()), triplet);
    assert_eq!(
        from_notes(&d).report.warnings,
        [
            "1 hit moved onto a step",
            "2 notes play at another time without play quantize"
        ]
    );
}

#[test]
fn notes_only_in_a_later_bar_stay_there() {
    let d = notes_region(&song(), 0, 2 * BAR, vec![note(BAR, 36, 100, S16)]);
    let made = from_notes(&d).doc;
    assert_eq!(first(&made).steps.len(), 32);
    assert_eq!(starts(&made), [(BAR, 36)]);
}

#[test]
fn bars_follow_the_meter() {
    let three = SequenceCmd::SetMeter {
        seq: S,
        meter: MeterMap::new(vec![MeterEntry {
            tick: Tick(0),
            meter: Meter { num: 3, den: 4 },
            key: KeySig::default(),
        }])
        .unwrap(),
    };
    let d = run(&song(), Command::Sequence(three));
    // Four bars of three quarters, the same in each.
    let hits = (0..4).map(|b| note(b * 3 * Q, 36, 100, S16)).collect();
    let d = notes_region(&d, 0, 12 * Q, hits);
    let made = from_notes(&d).doc;
    assert_eq!(first(&made).steps.len(), 12);
    assert_eq!(starts(&made), starts(&d));
}

/// Make Pattern refuses `d` with `words`.
fn not_made(d: &Document, words: &str) {
    let region = region(d);
    refused(d, PatternCmd::FromNotes { region }, words);
}

/// `d` with its region trimmed to `length` ticks from `start`.
fn trimmed(d: &Document, start: i64, length: i64) -> Document {
    let trim = RegionCmd::Trim {
        region: region(d),
        start: Tick(start),
        length: Tick(length),
    };
    run(d, Command::Region(trim))
}

/// A trimmed region becomes the pattern of what is heard: the notes and
/// controllers its edges hide go, whatever they are, and it says how many
/// notes. One undo brings them back.
#[test]
fn make_pattern_takes_only_what_is_heard() {
    let mut muted = note(3 * Q, 38, 100, S16);
    muted.mute = true;
    let cc = EventBody::Cc { index: 1, value: 5 };
    let d = notes_region(
        &song(),
        0,
        BAR,
        vec![
            note(0, 40, 100, S16),
            note(Q, 36, 100, S16),
            // The end cuts this one to half a sixteenth.
            note(2 * Q - S16, 36, 90, S16),
            EventSpec::new(Tick(2 * Q + 5), cc),
            muted,
            note(3 * Q, 37, 100, S16),
        ],
    );
    let d = trimmed(&d, Q, Q - S16 / 2);
    assert_eq!(heard(&d).len(), 2);
    let mut h = History::new(d.clone());
    let c = PatternCmd::FromNotes { region: region(&d) };
    let said = h
        .execute(&Command::Pattern(c), &ViewFilter::default())
        .unwrap();
    let after = h.doc().clone();
    assert_eq!(starts(&after), starts(&d));
    assert_eq!(row_notes(&after), [36], "no row for a hidden note");
    assert_eq!(events(&after).len(), 1, "a pattern owns no events");
    let words = "3 notes hidden by the trim were removed.";
    assert_eq!(
        said.warnings
            .iter()
            .filter(|w| w.contains("hidden"))
            .collect::<Vec<_>>(),
        [words]
    );
    assert!(validate(&after).is_empty());
    h.undo().unwrap();
    assert_eq!(h.doc(), &d);
}

#[test]
fn make_pattern_refuses() {
    let hit = || note(0, 36, 100, S16);
    let made = |extra: EventSpec| notes_region(&song(), 0, BAR, vec![hit(), extra]);
    assert_eq!(
        ONLY_NOTES,
        "This region also holds controllers or bends. A pattern keeps only notes."
    );
    let cc = EventBody::Cc { index: 1, value: 5 };
    not_made(&made(EventSpec::new(Tick(5), cc)), ONLY_NOTES);
    let mut bent = note(S16, 36, 100, S16);
    if let EventBody::Note { per_note, .. } = &mut bent.body {
        per_note.push_back(PerNoteCtl {
            kind: PerNoteKind::PitchBend,
            offset: Tick(0),
            value: 1,
        });
    }
    not_made(&made(bent), ONLY_NOTES);
    let mut tuned = note(S16, 36, 100, S16);
    if let EventBody::Note { attribute, .. } = &mut tuned.body {
        *attribute = Some(NoteAttribute { kind: 3, data: 1 });
    }
    not_made(&made(tuned), ONLY_NOTES);
    let mut channel = note(S16, 36, 100, S16);
    channel.group_channel = Some((0, 5));
    not_made(&made(channel.clone()), OWN_CHANNEL);
    // The same channel as the track's is still the note's own: it passes
    // the MIDI effects by. A row with a destination does so too.
    let to_kit = LaneCmd::SetDest {
        seq: S,
        lane: L,
        dest: Some(DestId(0)),
    };
    let kit = run(&add_dest(&song(), "Kit"), Command::Lane(to_kit));
    channel.group_channel = Some((0, 3));
    let d = notes_region(&kit, 0, BAR, vec![channel.clone()]);
    not_made(&d, OWN_CHANNEL);
    channel.dest = Some(DestId(0));
    let d = notes_region(&kit, 0, BAR, vec![channel]);
    assert_eq!(heard(&from_notes(&d).doc), heard(&d));

    assert_eq!(
        SILENT_NOTES,
        "This region has muted notes. Delete them first."
    );
    let mut muted = note(S16, 36, 100, S16);
    muted.mute = true;
    not_made(&made(muted), SILENT_NOTES);
    // All its notes hidden.
    let d = notes_region(&song(), 0, BAR, vec![hit()]);
    not_made(&trimmed(&d, Q, 3 * Q), NOT_NOTES);

    assert_eq!(
        TOO_MANY_STEPS,
        "A row has at most 64 steps. Split the region first."
    );
    let long = |bars: i64, every: i64| {
        let hits = (0..bars).step_by(every as usize);
        let hits = hits.map(|b| note(b * BAR, 36, 100, S16)).collect();
        notes_region(&song(), 0, bars * BAR, hits)
    };
    not_made(&long(5, 9), TOO_MANY_STEPS);
    // Four bars fit, and five or fifty that repeat each bar are one long.
    assert_eq!(first(&from_notes(&long(4, 9)).doc).steps.len(), 64);
    assert_eq!(first(&from_notes(&long(50, 1)).doc).steps.len(), 16);
    assert_eq!(first(&from_notes(&long(50, 2)).doc).steps.len(), 32);

    let many = (0..33).map(|n| note(0, n, 100, S16)).collect();
    not_made(&notes_region(&song(), 0, BAR, many), TOO_MANY_ROWS);
    // One bar that repeats would play 20,001 sixteenths.
    let many = (0..20_001).map(|i| note(i * S16, 36, 100, S16)).collect();
    not_made(
        &notes_region(&song(), 0, 20_001 * S16, many),
        "This pattern would play more than 20,000 notes. Split the region first.",
    );
    not_made(&notes_region(&song(), 0, BAR, vec![]), NOT_NOTES);
    not_made(&with(vec![row(36, StepSize::Eighth, "x")]), NOT_NOTES);
}

#[test]
fn a_replaced_region_keeps_its_pattern() {
    let d = with(vec![row(36, StepSize::Quarter, "x")]);
    let (id, kept) = (region(&d), pattern(&d));
    let mut spec = EventSpec::new(Tick(BAR), with_pattern(0, BAR, vec![]).body);
    if let EventBody::MidiRegion { pattern, .. } = &mut spec.body {
        *pattern = None;
    }
    let replace = |d: &Document, spec: &EventSpec| {
        let spec = spec.clone();
        run(d, Command::Event(EventCmd::Replace { event: id, spec }))
    };
    let moved = replace(&d, &spec);
    assert_eq!(moved.event(id).unwrap().0.tick, Tick(BAR));
    assert_eq!(pattern(&moved), kept);
    // One that brings a pattern gives the region that one.
    let other = with_pattern(0, BAR, vec![row(40, StepSize::Eighth, "x.")]);
    assert_eq!(first(&replace(&d, &other)).note, 40);
    // A region of notes stays one.
    let notes = notes_region(&song(), 0, BAR, vec![note(0, 36, 100, S16)]);
    let id = region(&notes);
    let rename = Command::Event(EventCmd::Replace { event: id, spec });
    assert!(run(&notes, rename).event(id).unwrap().0.pattern().is_none());
}

// ---- Copies of whole tracks and sequences ----

/// The patterns of each take of a lane, in order.
fn takes(d: &Document, seq: SeqId, lane: LaneId) -> Vec<Vec<StepPattern>> {
    let of = |e: &Event| e.pattern().map(|p| (**p).clone());
    let takes = d.lane(seq, lane).unwrap().takes.iter();
    takes
        .map(|t| t.events.values().filter_map(of).collect())
        .collect()
}

/// What sequence `seq` plays: tick, length, pitch and velocity.
fn notes_in(d: &Document, seq: SeqId) -> Vec<(i64, i64, u8, u16)> {
    let mut out: Vec<_> = flatten(d, seq, None, &ViewFilter::default())
        .unwrap()
        .map(|r| match r.body {
            EventBody::Note {
                pitch,
                velocity,
                duration,
                ..
            } => (r.tick.0, duration.0, pitch, velocity),
            other => panic!("{other:?}"),
        })
        .collect();
    out.sort_unstable();
    out
}

/// A song with a pattern on each of the track's two takes, the second
/// active.
fn two_takes() -> Document {
    let d = with(vec![row(36, StepSize::Sixteenth, "x..")]);
    let add = LaneCmd::AddTake {
        seq: S,
        lane: L,
        name: "Take 2".into(),
    };
    let d = run(&d, Command::Lane(add));
    let rows = vec![
        row(38, StepSize::EighthT, "x.x"),
        row(42, StepSize::Eighth, "x"),
    ];
    let d = insert_on(&d, 0, vec![with_pattern(BAR, BAR, rows)]);
    let each: Vec<usize> = takes(&d, S, L).iter().map(Vec::len).collect();
    assert_eq!(each, [1, 1]);
    d
}

#[test]
fn duplicate_track_keeps_the_patterns_of_all_takes() {
    let d = two_takes();
    let copy = LaneCmd::Duplicate { seq: S, lane: L };
    let made = run(&d, Command::Lane(copy));
    let lanes = &made.sequence(S).unwrap().lanes;
    let new = lanes.iter().find(|l| l.id != L).unwrap().id;
    assert_eq!(takes(&made, S, new), takes(&d, S, L));
    // Each take of the copy plays what the track's own does.
    for n in 0..2 {
        let play = |d: &Document, lane: LaneId| {
            let take = d.lane(S, lane).unwrap().takes[n].id;
            let pick = LaneCmd::SetActiveTake { seq: S, lane, take };
            run(d, Command::Lane(pick))
        };
        let once = notes_in(&play(&d, L), S);
        assert!(!once.is_empty());
        let twice: Vec<_> = once.iter().flat_map(|h| [*h, *h]).collect();
        assert_eq!(notes_in(&play(&play(&made, L), new), S), twice);
    }
}

#[test]
fn duplicate_sequence_keeps_the_patterns() {
    let d = two_takes();
    let made = run(&d, Command::Sequence(SequenceCmd::Duplicate { seq: S }));
    let new = made.sequences().values().find(|s| s.id != S).unwrap();
    assert_eq!(takes(&made, new.id, new.lanes[0].id), takes(&d, S, L));
    assert!(!notes_in(&d, S).is_empty());
    assert_eq!(notes_in(&made, new.id), notes_in(&d, S));
}

#[test]
fn make_private_copy_keeps_the_patterns() {
    let new = SequenceCmd::New { name: "T".into() };
    let d = run(&two_takes(), Command::Sequence(new));
    let t = d.sequences().values().find(|s| s.id != S).unwrap();
    let (seq, lane) = (t.id, t.lanes[0].id);
    let place = ReferenceCmd::Insert {
        seq,
        lane,
        tick: Tick(BAR),
        target: S,
        length: None,
        loop_count: LoopCount::Count(2),
        transpose: 0,
    };
    let d = run(&d, Command::Reference(place));
    let take = d.lane(seq, lane).unwrap().active().unwrap();
    let event = take.events.values().next().unwrap().id;
    let made = run(
        &d,
        Command::Reference(ReferenceCmd::MakePrivateCopy { event }),
    );
    let EventBody::Reference { seq: copy, .. } = made.event(event).unwrap().0.body else {
        panic!("a reference");
    };
    assert_ne!(copy, S);
    let copied = made.sequence(copy).unwrap().lanes[0].id;
    assert_eq!(takes(&made, copy, copied), takes(&d, S, L));
    assert!(!notes_in(&d, seq).is_empty());
    assert_eq!(notes_in(&made, seq), notes_in(&d, seq));
}
