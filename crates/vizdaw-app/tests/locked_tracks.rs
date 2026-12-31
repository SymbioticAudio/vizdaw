//! The editors on a locked track: a press there selects, and says once that
//! the track is locked instead of dragging, drawing or erasing. The core is
//! what refuses (core-ffi's `lock` tests); here nothing moves first, nothing
//! is said twice, and what a lock leaves free still works.

mod support;

use std::sync::Arc;

use vizdaw_app::arrangement::{
    ArrangementFrame, ArrangementHit, Edge, Geometry, LanePress, MachineEvent, Modifiers, Point,
    TimeAxis,
};
use vizdaw_app::automation_lane::{LaneHit, LaneView};
use vizdaw_app::clipboard::{self, EditPane};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, Tool};
use vizdaw_app::piano_roll::{
    ExpressionFrame, ExpressionStroke, PitchAxis, RollPointer, SIDE, StripFrame, StripPointer,
};
use vizdaw_app::strip_chart::{ChartSlot, StripLane, StripMode, StripPoint};
use vizdaw_app::testing::{AudioFakeOptions, FakeSession, audio_fake_with, region_out_fake};
use vizdaw_app::{DocSession, DocumentModel, commands};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, LaneRef, RegionEdit};
use vizdaw_ffi::events::{AutomationRow, EventKindRow, EventRow, SegmentShapeRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::step::{NoteValueRow, StepInputRow};
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{NoteInRow, Session};

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const TPP: f64 = 384.;
const PANE: DetailSlot = DetailSlot::Pane;
const LOCKED: &str = "Bass is locked. Nothing was changed.";
const NONE: Modifiers = Modifiers::NONE;

/// Four MIDI tracks, "Keys", "Bass", "Pad" and "Lead"; each has one region
/// over bars 1 and 2 with two notes, and Bass has three fader points and is
/// a drum track.
struct Song {
    session: Arc<Session>,
    d: DocumentModel,
    seq: u64,
    lanes: Vec<u64>,
}

fn song() -> Song {
    let session = Session::new_empty().unwrap();
    let seq = session.snapshot().unwrap().sequences[0].id;
    let old: Vec<u64> = session.lanes(seq).unwrap().iter().map(|l| l.id).collect();
    let lane_edit = |edit| session.edit(EditCommand::Lane { edit }, None).unwrap();
    for lane in old {
        lane_edit(LaneEdit::Remove { seq, lane });
    }
    let mut after = None;
    for name in ["Keys", "Bass", "Pad", "Lead"] {
        session.new_track(seq, TrackKindRow::Midi, after).unwrap();
        let lane = session.lanes(seq).unwrap().last().unwrap().id;
        let name = name.to_owned();
        lane_edit(LaneEdit::Rename { seq, lane, name });
        after = Some(lane);
    }
    let lanes: Vec<u64> = session.lanes(seq).unwrap().iter().map(|l| l.id).collect();
    let mut d = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
    d.select(Some(seq));
    for (i, &lane) in lanes.iter().enumerate() {
        let note = |tick| EventRow {
            pitch: 60 + i as u8,
            velocity: 0x8000,
            duration: 960,
            ..EventRow::blank(0, tick, EventKindRow::Note)
        };
        assert!(d.edit(EditCommand::Region {
            edit: RegionEdit::Insert {
                seq,
                lane,
                tick: 0,
                length: 2 * BAR,
                name: None,
                events: vec![note(0), note(BAR)],
            },
        }));
    }
    d.toggle_arrange_lanes(seq, lanes[1]);
    let target = d.arrange_lanes(seq, lanes[1])[0];
    let point = |tick, value| EventRow {
        automation: Some(AutomationRow {
            target,
            value,
            shape: SegmentShapeRow::Straight,
        }),
        ..EventRow::blank(0, tick, EventKindRow::Automation)
    };
    assert!(d.edit(EditCommand::Event {
        edit: EventEdit::Insert {
            seq,
            lane: lanes[1],
            events: vec![point(BAR, 0.5), point(2 * BAR, 0.25), point(3 * BAR, 0.5)],
        },
    }));
    assert!(d.mark_drum_lane(seq, lanes[1], true));
    d.clear_selection();
    Song {
        session,
        d,
        seq,
        lanes,
    }
}

type Shape = Vec<Vec<EventRow>>;

impl Song {
    fn lock(&mut self, at: usize, locked: bool) {
        let (seq, lanes) = (self.seq, vec![self.lanes[at]]);
        assert!(self.d.edit(EditCommand::Lane {
            edit: LaneEdit::SetLocked { seq, lanes, locked },
        }));
    }

    fn full(&self, at: usize) -> Vec<EventRow> {
        self.d.lane_events(self.seq, self.lanes[at]).to_vec()
    }

    fn all(&self) -> Shape {
        (0..4).map(|i| self.full(i)).collect()
    }

    fn notes(&self, at: usize) -> Vec<u64> {
        let events = self.full(at).into_iter();
        let notes = events.filter(|e| e.kind == EventKindRow::Note);
        notes.map(|e| e.id).collect()
    }

    fn select(&mut self, at: &[usize], events: Vec<u64>) {
        let seq = self.seq;
        let lane = |i: &usize| LaneRef {
            seq,
            lane: self.lanes[*i],
        };
        self.d.set_selection(SelectionRow {
            time_range: None,
            lanes: at.iter().map(lane).collect(),
            events,
        });
    }

    fn pick(&mut self, at: usize) {
        self.d.clear_selection();
        let block = self.d.blocks(self.lanes[at])[0].clone();
        self.d.select_block(self.lanes[at], &block, false);
    }

    fn open(&mut self, at: Option<usize>, kind: DetailEditorKind) {
        let seq = self.seq;
        let target = match at {
            Some(i) => EditorTarget::Lane {
                seq,
                lane: self.lanes[i],
            },
            None => EditorTarget::Sequence { seq },
        };
        self.d.open_detail(target, Some(kind));
        self.d.set_edit_pane(EditPane::Detail(PANE));
    }

    /// A drag in the arrangement from `from` over `moves` to the last of
    /// them, on what `hit` names.
    fn block_drag(&mut self, hit: ArrangementHit, from: Point, moves: &[Point], option: bool) {
        let modifiers = if option { Modifiers::OPTION } else { NONE };
        let frame = frame();
        let (mut block, mut edge) = (None, None);
        let begin = MachineEvent::Begin {
            hit: hit.clone(),
            from,
            modifiers,
        };
        let step = |to| MachineEvent::Move {
            hit: hit.clone(),
            from,
            to,
            modifiers,
        };
        let mut batches = vec![vec![begin, step(moves[0])]];
        batches.extend(moves[1..].iter().map(|to| vec![step(*to)]));
        batches.push(vec![MachineEvent::End {
            hit: hit.clone(),
            from,
            to: *moves.last().unwrap(),
            modifiers,
        }]);
        for events in batches {
            self.d.edge_drag_events(&mut edge, &events, &frame);
            self.d.block_drag_events(&mut block, &events, &frame);
        }
    }

    /// A press in the Piano Roll at `from`, dragged over `moves`.
    fn roll_drag(&mut self, tool: Tool, from: Point, moves: &[Point]) {
        self.d.set_tool(tool);
        let frame = self.d.roll_frame(
            TimeAxis::new(96., 0),
            PitchAxis::new(10., 0.),
            2_000.,
            1_280.,
        );
        let mut p = RollPointer::default();
        self.d.roll_mouse_down(&mut p, &frame, from, 1, NONE);
        for to in moves {
            self.d.roll_mouse_drag(&mut p, &frame, *to, NONE);
        }
        let to = moves.last().copied().unwrap_or(from);
        self.d.roll_mouse_up(&mut p, &frame, to, NONE);
    }
}

fn at(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn x(tick: i64) -> f32 {
    (tick as f64 / TPP) as f32
}

/// The middle of the note of the track at `i` that starts at `tick`.
fn on_note(i: usize, tick: i64) -> Point {
    at((tick + 480) as f32 / 96., (127 - 60 - i) as f32 * 10. + 5.)
}

fn frame() -> ArrangementFrame {
    ArrangementFrame {
        geometry: Geometry::default(),
        axis: TimeAxis::new(TPP, 0),
    }
}

/// In the row of the track at `i`. Bass's lane is the third row.
fn in_row(i: usize, px: f32) -> Point {
    let row = if i > 1 { i + 1 } else { i };
    at(px, Geometry::default().row_top(row) + 30.)
}

fn lane_view() -> LaneView {
    LaneView {
        axis: TimeAxis::new(TPP, 0),
        top: 0.,
        height: 100.,
        min: 0.,
        max: 1.,
    }
}

/// Every press that edits Bass: its name and what it does.
type Act = Box<dyn Fn(&mut Song)>;

fn presses() -> Vec<(&'static str, Act)> {
    let mut out: Vec<(&'static str, Act)> = vec![];
    let mut add = |name, act: Act| out.push((name, act));
    let block = |s: &Song| ArrangementHit::Block {
        lane: s.lanes[1],
        index: 0,
    };

    // The arrangement.
    add(
        "drag a region",
        Box::new(move |s| {
            let moves = [160., 240., 320.].map(|px| in_row(1, px));
            s.block_drag(block(s), in_row(1, 100.), &moves, false);
        }),
    );
    add(
        "drag a region to a free track",
        Box::new(move |s| {
            let moves = [in_row(1, 740.), in_row(2, 740.), in_row(3, 740.)];
            s.block_drag(block(s), in_row(1, 100.), &moves, false);
        }),
    );
    add(
        "copy a region along its track",
        Box::new(move |s| {
            let moves = [600., 700., 740.].map(|px| in_row(1, px));
            s.block_drag(block(s), in_row(1, 100.), &moves, true);
        }),
    );
    add(
        "trim a region",
        Box::new(|s| {
            let edge = ArrangementHit::Edge {
                lane: s.lanes[1],
                index: 0,
                edge: Edge::Right,
            };
            let moves = [280., 240., 160.].map(|px| in_row(1, px));
            s.block_drag(edge, in_row(1, x(2 * BAR) - 2.), &moves, false);
        }),
    );

    // The automation lane.
    let lane = |tool, modifiers, hit, from: (f32, f32), to: (f32, f32)| -> Act {
        Box::new(move |s| {
            let press = LanePress {
                hit,
                from,
                tool,
                modifiers,
            };
            let half = ((from.0 + to.0) / 2., (from.1 + to.1) / 2.);
            for p in [half, to, half, to] {
                s.d.lane_drag(s.seq, s.lanes[1], 0, press, p, &lane_view());
            }
            s.d.lane_release(to, &lane_view());
        })
    };
    let (middle, body) = (x(BAR + BAR / 2), x(BAR / 2));
    let empty = LaneHit::Empty {
        tick: BAR / 2,
        value: 0.9,
    };
    let (arrow, pencil, eraser) = (Tool::Arrow, Tool::Pencil, Tool::Eraser);
    let segment = LaneHit::Segment(0);
    let point = LaneHit::Point(0);
    add(
        "drag a point",
        lane(arrow, NONE, point, (x(BAR), 50.), (x(BAR + Q), 20.)),
    );
    add(
        "drag a segment",
        lane(arrow, NONE, segment, (middle, 62.), (middle, 30.)),
    );
    add(
        "bend a segment",
        lane(
            arrow,
            Modifiers::OPTION,
            segment,
            (middle, 62.),
            (middle, 30.),
        ),
    );
    add(
        "draw points",
        lane(pencil, NONE, empty, (body, 10.), (x(3 * BAR), 80.)),
    );
    add(
        "erase points",
        lane(eraser, NONE, empty, (body, 10.), (x(3 * BAR + Q), 80.)),
    );
    let click = |tool, hit| -> Act {
        Box::new(move |s| {
            s.d.lane_click(s.seq, s.lanes[1], 0, hit, tool, NONE);
        })
    };
    add("click a point in", click(pencil, empty));
    add("click a point away", click(eraser, point));

    // The Piano Roll, of the track and of the whole sequence.
    for (whole, names) in [
        (
            false,
            [
                "roll: drag a note",
                "roll: erase",
                "roll: click a note away",
            ],
        ),
        (
            true,
            [
                "whole roll: drag a note",
                "whole roll: erase",
                "whole roll: click a note away",
            ],
        ),
    ] {
        let one = (!whole).then_some(1);
        let from = on_note(1, 0);
        let along = [40., 80., 160.].map(|px| at(px, from.y));
        for (name, tool, moves) in [
            (names[0], arrow, along.to_vec()),
            (names[1], eraser, along.to_vec()),
            (names[2], eraser, vec![]),
        ] {
            add(
                name,
                Box::new(move |s| {
                    s.open(one, DetailEditorKind::PianoRoll);
                    s.roll_drag(tool, from, &moves);
                }),
            );
        }
    }
    add(
        "roll: drag notes of two tracks",
        Box::new(|s| {
            s.open(None, DetailEditorKind::PianoRoll);
            let both = [s.notes(0), s.notes(1)].concat();
            s.select(&[0, 1], both);
            let from = on_note(0, 0);
            let moves = [40., 80., 160.].map(|px| at(px, from.y));
            s.roll_drag(Tool::Arrow, from, &moves);
        }),
    );
    for (name, moves) in [
        ("roll: draw a note", vec![at(260., 25.), at(300., 25.)]),
        ("roll: click a note in", vec![]),
    ] {
        add(
            name,
            Box::new(move |s| {
                s.open(Some(1), DetailEditorKind::PianoRoll);
                s.roll_drag(Tool::Pencil, at(200., 25.), &moves);
            }),
        );
    }
    for (name, drag) in [("draw expression", true), ("tap expression", false)] {
        add(
            name,
            Box::new(move |s| {
                s.open(Some(1), DetailEditorKind::PianoRoll);
                s.d.set_tool(Tool::Pencil);
                let frame = ExpressionFrame {
                    axis: TimeAxis::new(96., 0),
                    height: 96.,
                };
                let mut p = ExpressionStroke::default();
                s.d.expression_began_in(PANE, &mut p, at(SIDE + 2., 20.));
                if drag {
                    for px in [20., 40., 60., 80.] {
                        s.d.expression_moved_in(PANE, &mut p, &frame, at(SIDE + px, 60.));
                    }
                }
                s.d.expression_ended_in(PANE, &mut p, &frame);
            }),
        );
    }

    // The Drum Grid.
    for (name, from, erase, drag) in [
        ("grid: paint", BAR / 2, false, true),
        ("grid: erase", 0, true, true),
        ("grid: click a hit in", BAR / 2, false, false),
        ("grid: click a hit away", 0, true, false),
    ] {
        add(
            name,
            Box::new(move |s| {
                s.open(Some(1), DetailEditorKind::DrumGrid);
                s.d.drum_stroke_began(0, 0, from, from, 1, None, erase);
                if drag {
                    for i in 1..5 {
                        s.d.drum_stroke_moved(from + i * Q, 1, None);
                    }
                }
                let to = if drag { from + BAR } else { from };
                s.d.drum_stroke_ended(to, 1, None);
            }),
        );
    }

    // The Strip Chart.
    for (name, mode, row) in [
        ("chart: modify", StripMode::Modify, StripLane::Velocity),
        ("chart: draw", StripMode::Draw, StripLane::Controller(1)),
        ("chart: erase", StripMode::Erase, StripLane::Controller(1)),
    ] {
        add(
            name,
            Box::new(move |s| {
                s.open(Some(1), DetailEditorKind::StripChart);
                s.d.set_strip_row(ChartSlot::Pane, 0, row);
                s.d.update_strip_settings(|x| x.mode = mode);
                chart_stroke(s, 1_000);
            }),
        );
    }
    out
}

/// A stroke on the chart's first row, over the first two bars.
fn chart_stroke(s: &mut Song, value: i64) {
    let p = |tick, value| StripPoint { tick, value };
    s.d.strip_stroke_began(ChartSlot::Pane, 0, p(0, value), false);
    for i in 1..5 {
        s.d.strip_stroke_moved(ChartSlot::Pane, p(i * Q, value + 5 * i));
    }
    s.d.strip_stroke_ended(ChartSlot::Pane, p(2 * BAR, value + 20));
}

/// Dragging, drawing or erasing on a locked track, in each editor: nothing
/// changes, not even while the button is down, there is no undo step, and
/// one message, however far the pointer goes.
#[test]
fn a_press_on_a_locked_region_selects_but_does_not_drag() {
    let mut wrong = vec![];
    for (name, act) in presses() {
        // It does something on a free track.
        let mut s = song();
        // Erasing needs a value there.
        let cc = EventRow {
            value2: 1,
            value: 5,
            ..EventRow::blank(0, Q, EventKindRow::Cc)
        };
        let (seq, lane) = (s.seq, s.lanes[1]);
        assert!(s.d.edit(EditCommand::Event {
            edit: EventEdit::Insert {
                seq,
                lane,
                events: vec![cc],
            },
        }));
        let before = s.all();
        act(&mut s);
        if s.all() == before {
            wrong.push(format!("{name}: does nothing on a free track"));
        }
        while s.all() != before {
            s.d.undo();
        }
        s.lock(1, true);
        s.d.clear_selection();
        let (undo, sets) = (s.d.snapshot().undo_label.clone(), s.d.status_sets());
        act(&mut s);
        let said = s.d.status_sets() - sets;
        if s.all() != before {
            wrong.push(format!("{name}: changed the song"));
        }
        if s.d.snapshot().undo_label != undo || s.d.gesture().is_some() {
            wrong.push(format!("{name}: left a step or a drag"));
        }
        if said != 1 || s.d.status() != Some(LOCKED) {
            wrong.push(format!("{name}: {said} messages, {:?}", s.d.status()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The refusal comes with the first move, not at the release: nothing
/// moves under the pointer, and no edit is open meanwhile.
#[test]
fn nothing_moves_under_the_pointer_on_a_locked_track() {
    let mut s = song();
    s.lock(1, true);
    let (seq, lane) = (s.seq, s.lanes[1]);
    let bend = Modifiers::OPTION;
    let (middle, point) = (x(BAR + BAR / 2), x(BAR));
    for (hit, from, modifiers) in [
        (LaneHit::Point(0), (point, 50.), NONE),
        (LaneHit::Segment(0), (middle, 62.), NONE),
        (LaneHit::Segment(0), (middle, 62.), bend),
    ] {
        let drawn = s.d.lane_points(seq, lane, 0);
        let sets = s.d.status_sets();
        let press = LanePress {
            hit,
            from,
            tool: Tool::Arrow,
            modifiers,
        };
        for i in 1..5 {
            let to = (from.0 + 4. * i as f32, from.1 - 8. * i as f32);
            s.d.lane_drag(seq, lane, 0, press, to, &lane_view());
            assert_eq!(s.d.lane_points(seq, lane, 0), drawn, "{hit:?}");
            let said = (s.d.status(), s.d.status_sets());
            assert_eq!(said, (Some(LOCKED), sets + 1), "{hit:?}");
        }
        s.d.lane_release((from.0, 0.), &lane_view());
    }

    // A region, held.
    let hit = ArrangementHit::Block { lane, index: 0 };
    let (from, to) = (in_row(1, 100.), in_row(1, 200.));
    let events = [
        MachineEvent::Begin {
            hit: hit.clone(),
            from,
            modifiers: NONE,
        },
        MachineEvent::Move {
            hit,
            from,
            to,
            modifiers: NONE,
        },
    ];
    let (mut block, sets) = (None, s.d.status_sets());
    s.d.block_drag_events(&mut block, &events, &frame());
    assert!(block.is_none() && s.d.gesture().is_none());
    assert_eq!((s.d.status(), s.d.status_sets()), (Some(LOCKED), sets + 1));

    // A drum hit, held.
    s.open(Some(1), DetailEditorKind::DrumGrid);
    let sets = s.d.status_sets();
    s.d.drum_stroke_began(0, 0, BAR / 2, BAR / 2, 1, None, false);
    s.d.drum_stroke_moved(BAR, 1, None);
    assert!(s.d.gesture().is_none());
    assert_eq!((s.d.status(), s.d.status_sets()), (Some(LOCKED), sets + 1));
}

/// A click still selects: a region, a note, a point, and a rubber band.
#[test]
fn what_is_on_a_locked_track_can_be_selected() {
    let mut s = song();
    s.lock(1, true);
    let sets = s.d.status_sets();
    s.pick(1);
    let region = s.d.blocks(s.lanes[1])[0].region.unwrap();
    assert!(s.d.selection().events.contains(&region));
    s.d.clear_selection();
    s.open(Some(1), DetailEditorKind::PianoRoll);
    s.roll_drag(Tool::Arrow, on_note(1, 0), &[]);
    assert_eq!(s.d.selection().events, [s.notes(1)[0]]);
    let (seq, lane) = (s.seq, s.lanes[1]);
    let point = LaneHit::Point(0);
    s.d.lane_click(seq, lane, 0, point, Tool::Arrow, NONE);
    assert_eq!(s.d.selection().events.len(), 1);
    let press = LanePress {
        hit: LaneHit::Empty {
            tick: BAR / 2,
            value: 0.9,
        },
        from: (x(BAR / 2), 10.),
        tool: Tool::Arrow,
        modifiers: NONE,
    };
    let to = (x(3 * BAR + Q), 100.);
    s.d.lane_drag(seq, lane, 0, press, to, &lane_view());
    s.d.lane_release(to, &lane_view());
    assert_eq!(s.d.selection().events.len(), 3);
    assert_eq!(s.d.status_sets(), sets, "{:?}", s.d.status());
}

/// Nothing moves before the refusal: no edit opens, on a fake that would
/// take it. The audio views: a region's handles, the Piano Roll's region
/// strip, and the Audio Editor.
#[test]
fn a_press_on_a_locked_audio_region_opens_no_edit() {
    use vizdaw_app::audio_editor::geometry::{self, wave_rect};
    use vizdaw_app::audio_editor::{AudioHandle, RegionHandle};
    use vizdaw_app::region_handles::RegionHandleHit;

    let lock = |f: &FakeSession, lane: u64| {
        let mut rows = f.lanes_of(3);
        let row = rows.iter_mut().find(|l| l.id == lane).unwrap();
        row.locked = true;
        row.name = "Bass".into();
        f.set_lanes(3, rows);
    };
    let edits = |f: &FakeSession| support::edit_calls(f);

    // A fade handle.
    let f = region_out_fake();
    lock(&f, 33);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let hit = RegionHandleHit {
        lane: LaneRef { seq: 3, lane: 33 },
        row: m.lane_events(3, 33)[0].clone(),
        handle: RegionHandle::Gain,
        rect: vizdaw_app::arrangement::Rect {
            x: 0.,
            y: 0.,
            width: 160.,
            height: 40.,
        },
    };
    let from = at(70., 2.);
    let mut events = vec![MachineEvent::Begin {
        hit: hit.clone(),
        from,
        modifiers: NONE,
    }];
    events.extend((1..6).map(|i| MachineEvent::Move {
        hit: hit.clone(),
        from,
        to: at(70., 2. + 5. * i as f32),
        modifiers: NONE,
    }));
    events.push(MachineEvent::End {
        hit,
        from,
        to: at(70., 30.),
        modifiers: NONE,
    });
    let mut held = None;
    let sets = m.status_sets();
    m.handle_drag_events(&mut held, &events, |h| Some(h));
    assert_eq!(edits(&f), Vec::<String>::new());
    assert_eq!((m.status(), m.status_sets()), (Some(LOCKED), sets + 1));

    // The region strip.
    m.open_detail(
        EditorTarget::Sequence { seq: 3 },
        Some(DetailEditorKind::PianoRoll),
    );
    f.clear_calls();
    let strip = StripFrame {
        lines: m.roll_region_lines_in(PANE),
        axis: TimeAxis::new(96., 0),
    };
    let mut p = StripPointer::default();
    let sets = m.status_sets();
    m.strip_mouse_down_in(PANE, &mut p, &strip, at(SIDE + 200., 15.), 1, NONE);
    for px in [220., 260., 300.] {
        m.strip_mouse_drag_in(PANE, &mut p, &strip, at(SIDE + px, 15.), NONE);
    }
    m.strip_mouse_up_in(PANE, &mut p, &strip, at(SIDE + 300., 15.), NONE);
    assert_eq!(edits(&f), Vec::<String>::new());
    assert_eq!((m.status(), m.status_sets()), (Some(LOCKED), sets + 1));

    // The Audio Editor.
    let f = audio_fake_with(AudioFakeOptions::default());
    lock(&f, 30);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| {
        use vizdaw_app::editor::{PaneSide, PaneView};
        let main = l.views.main;
        let audio = Some(PaneView::AudioEditor);
        l.views
            .set_pane(PaneSide::Bottom, audio, Some(true), None, main)
            .unwrap();
    });
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![],
        events: vec![71],
    });
    m.audio_editor_sync(600.);
    f.clear_calls();
    let wave = wave_rect(vizdaw_app::arrangement::Rect {
        x: 0.,
        y: 0.,
        width: 644.,
        height: 218.,
    });
    let row = m.edited_region().unwrap().row;
    for (handle, rect) in geometry::drawn(&row, &m.audio_axis(), wave) {
        if handle == AudioHandle::Crossfade {
            continue;
        }
        let from = at(rect.x + rect.width / 2., rect.y + rect.height / 2.);
        let sets = m.status_sets();
        let mut press = m.audio_press(from, wave, false).expect("a handle");
        for i in 1..6 {
            let to = at(from.x + 8. * i as f32, from.y + 8. * i as f32);
            assert_eq!(m.audio_drag(&mut press, to, false), None, "{handle:?}");
        }
        m.audio_release(press, at(from.x + 60., from.y + 60.), false);
        assert_eq!(edits(&f), Vec::<String>::new(), "{handle:?}");
        let said = (m.status(), m.status_sets());
        assert_eq!(said, (Some(LOCKED), sets + 1), "{handle:?}");
    }
}

/// Review Focus 4: a region of a free track dragged over a locked one, and
/// let go there, is back where it was, with one message for 50 moves.
#[test]
fn a_drag_onto_a_locked_track_goes_back() {
    for option in [false, true] {
        let mut s = song();
        s.lock(1, true);
        let before = s.all();
        let undo = s.d.snapshot().undo_label.clone();
        let sets = s.d.status_sets();
        let hit = ArrangementHit::Block {
            lane: s.lanes[0],
            index: 0,
        };
        let moves: Vec<Point> = (0..50).map(|i| in_row(1, 100. + 10. * i as f32)).collect();
        s.block_drag(hit, in_row(0, 100.), &moves, option);
        assert_eq!(s.all(), before, "option {option}");
        assert_eq!(s.d.snapshot().undo_label, undo, "option {option}");
        assert!(s.d.gesture().is_none());
        assert_eq!(s.d.status(), Some(LOCKED));
        assert_eq!(s.d.status_sets(), sets + 1, "option {option}");
    }
}

/// Copying is no change of a locked track: ⌥-drag to a free one works.
#[test]
fn a_region_is_copied_off_a_locked_track() {
    let mut s = song();
    s.lock(1, true);
    let before = s.all();
    let hit = ArrangementHit::Block {
        lane: s.lanes[1],
        index: 0,
    };
    let along = 100. + x(4 * BAR);
    let moves = [in_row(1, 120.), in_row(2, 120.), in_row(2, along)];
    s.block_drag(hit, in_row(1, 100.), &moves, true);
    assert_eq!(s.full(1), before[1]);
    let pitches: Vec<(i64, u8)> = s
        .full(2)
        .iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .map(|e| (e.tick, e.pitch))
        .collect();
    let want = [(0, 62), (BAR, 62), (4 * BAR, 61), (5 * BAR, 61)];
    assert_eq!(pitches, want, "{:?}", s.d.status());
}

/// A locked track among others does not stop the work on those: the Eraser
/// and the Pencil of the whole song's roll, and the tempo on the chart of a
/// locked track.
#[test]
fn a_locked_track_beside_stops_nothing() {
    let mut s = song();
    s.lock(1, true);
    let sets = s.d.status_sets();
    s.open(None, DetailEditorKind::PianoRoll);
    let from = on_note(0, 0);
    s.roll_drag(Tool::Eraser, from, &[at(40., from.y), at(80., from.y)]);
    assert_eq!(s.notes(0).len(), 1);
    // Insert Into is the first track.
    s.roll_drag(Tool::Pencil, at(200., 25.), &[at(300., 25.)]);
    assert_eq!(s.notes(0).len(), 2);

    // Sweeping on over a locked note brings all of them back.
    let before = s.all();
    let from = on_note(0, BAR);
    let over = on_note(1, BAR);
    s.roll_drag(Tool::Eraser, from, &[at(over.x, over.y - 4.), over, over]);
    assert_eq!(s.all(), before);
    assert_eq!((s.d.status(), s.d.status_sets()), (Some(LOCKED), sets + 1));

    s.open(Some(1), DetailEditorKind::StripChart);
    s.d.set_strip_row(ChartSlot::Pane, 0, StripLane::Tempo);
    s.d.update_strip_settings(|x| x.mode = StripMode::Draw);
    let tempo = |s: &Song| s.session.sequence_info(s.seq).unwrap().tempo;
    let was = tempo(&s);
    chart_stroke(&mut s, 90_000);
    assert_ne!(tempo(&s), was, "{:?}", s.d.status());
}

/// Opening the Drum Grid turns a track into a drum track by itself; not a
/// locked one, and without a word.
#[test]
fn opening_the_drum_grid_on_a_locked_track_changes_nothing() {
    let mut s = song();
    let is_drum = |s: &Song, i: usize| s.d.lanes()[i].is_drum;
    s.lock(2, true);
    let (version, sets) = (s.d.snapshot().version, s.d.status_sets());
    let status = s.d.status().map(str::to_owned);
    s.open(Some(2), DetailEditorKind::DrumGrid);
    assert!(s.d.drum_showing());
    assert!(!is_drum(&s, 2));
    assert_eq!(s.session.snapshot().unwrap().version, version);
    assert_eq!(s.d.status_sets(), sets);
    assert_eq!(s.d.status(), status.as_deref());
    // Unlocked, opening it does as ever.
    s.lock(2, false);
    s.open(Some(2), DetailEditorKind::DrumGrid);
    assert!(is_drum(&s, 2));
}

fn played(pitch: u8, on: bool) -> NoteInRow {
    NoteInRow {
        pitch,
        velocity: if on { 0x8000 } else { 0 },
        channel: 0,
        on,
    }
}

/// Step entry does not start on a locked track. On one that is locked
/// meanwhile every step is refused, a chord once, the position stays, and
/// it goes on after an unlock.
#[test]
fn step_entry_on_a_locked_track_is_refused_once_and_does_not_advance() {
    let mut s = song();
    let track = SelectionRow {
        time_range: None,
        lanes: vec![LaneRef {
            seq: s.seq,
            lane: s.lanes[1],
        }],
        events: vec![],
    };
    s.d.locate(4 * BAR);
    s.lock(1, true);
    s.d.set_selection(track);
    let sets = s.d.status_sets();
    let run = commands::perform_from_menu("step.entry", &mut s.d);
    assert_eq!(run.unwrap_err().message, LOCKED);
    assert!(!s.d.step_entry_on());
    assert_eq!((s.d.status(), s.d.status_sets()), (Some(LOCKED), sets + 1));

    s.lock(1, false);
    commands::perform_from_menu("step.entry", &mut s.d).unwrap();
    let tick = |s: &Song| s.d.step_state_row().map(|r| (r.tick, r.steps));
    s.d.receive_step_notes(&[played(60, true), played(60, false)]);
    assert_eq!(tick(&s), Some((4 * BAR + Q, 1)));
    // A key goes down, then the track is locked.
    s.d.receive_step_notes(&[played(62, true)]);
    s.lock(1, true);
    let before = s.all();
    let sets = s.d.status_sets();
    s.d.receive_step_notes(&[
        played(65, true),
        played(69, true),
        played(62, false),
        played(65, false),
        played(69, false),
    ]);
    assert_eq!((s.d.status(), s.d.status_sets()), (Some(LOCKED), sets + 1));
    for (i, input) in [
        StepInputRow::Rest,
        StepInputRow::Tie,
        StepInputRow::DeleteLast,
    ]
    .into_iter()
    .enumerate()
    {
        let e = s.d.step_input(input.clone()).unwrap_err();
        assert_eq!(e.message, LOCKED, "{input:?}");
        assert_eq!(s.d.status_sets(), sets + 2 + i as u64, "{input:?}");
    }
    assert!(s.d.enter_step_pitches(&[60]).is_err());
    assert_eq!(s.all(), before);
    assert_eq!(tick(&s), Some((4 * BAR + Q, 1)));
    // Choosing the next step's length changes nothing on the track.
    let value = NoteValueRow::Eighth;
    s.d.step_input(StepInputRow::Value { value }).unwrap();

    s.lock(1, false);
    s.d.receive_step_notes(&[played(64, true), played(64, false)]);
    assert_eq!(tick(&s), Some((4 * BAR + Q + Q / 2, 2)));
}

#[test]
fn copy_from_locked_paste_elsewhere_works() {
    let mut s = song();
    s.lock(1, true);
    let before = s.full(1);
    s.pick(1);
    clipboard::run(clipboard::COPY, &[], &mut s.d).unwrap();
    s.select(&[2], vec![]);
    s.d.locate(4 * BAR);
    s.d.set_edit_pane(EditPane::Arrange);
    clipboard::run(clipboard::PASTE, &[], &mut s.d).unwrap();
    assert_eq!(s.notes(2).len(), 4);
    assert_eq!(s.full(1), before);

    // Onto the locked track it is refused, and the clipboard keeps it.
    s.select(&[1], vec![]);
    let sets = s.d.status_sets();
    let e = clipboard::run(clipboard::PASTE, &[], &mut s.d).unwrap_err();
    assert_eq!(e.message, LOCKED);
    assert_eq!(s.d.status_sets(), sets + 1);
    assert_eq!(s.full(1), before);
    assert_eq!(s.d.clip_pitches(), [61, 61]);
}

#[test]
fn cut_is_refused_and_keeps_the_clipboard() {
    let mut s = song();
    s.pick(0);
    clipboard::run(clipboard::COPY, &[], &mut s.d).unwrap();
    s.lock(1, true);
    let before = s.all();
    s.pick(1);
    let sets = s.d.status_sets();
    let e = clipboard::run(clipboard::CUT, &[], &mut s.d).unwrap_err();
    assert_eq!(e.message, LOCKED);
    assert_eq!((s.d.status(), s.d.status_sets()), (Some(LOCKED), sets + 1));
    assert_eq!(s.all(), before);
    assert_eq!(s.d.clip_pitches(), [60, 60]);
}
