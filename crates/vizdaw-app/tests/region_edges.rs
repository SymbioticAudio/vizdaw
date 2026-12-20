//! Trimming region edges in the arrangement (slice midi-regions Task 10):
//! the edge zones, the cursor, and a drag of an edge as one Trim Region
//! step, played against the model with the tool machine.

mod support;

use std::sync::Arc;

use support::{FakeSession, edit_calls, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{
    ArrangeCursor, ArrangementFrame, ArrangementHit, BlockDragState, EDGE_PX, Edge, EdgeDragState,
    Geometry, MachineEvent, Modifiers, Point, TimeAxis, ToolMachine, edge_at,
};
use vizdaw_app::editor::{Snap, Tool};
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{AudioEdit, EditCommand, RegionEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};
use vizdaw_ffi::{MediaOriginRow, MediaRow};

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const FOUR_FOUR: [MeterEntryRow; 1] = [MeterEntryRow {
    tick: 0,
    num: 4,
    den: 4,
    sharps: 0,
    minor: false,
}];
const NONE: Modifiers = Modifiers::NONE;

fn p(x: f32, y: f32) -> Point {
    Point { x, y }
}

/// 384 ticks a point: a 4/4 bar is 160 points, a quarter 40.
fn axis() -> TimeAxis {
    TimeAxis::new(384., 0)
}

fn off() -> Snap {
    Snap {
        enabled: false,
        ..Snap::default()
    }
}

fn region_block(kind: BlockKind, start: i64, end: i64) -> BlockRow {
    BlockRow {
        kind,
        region: Some(5),
        ..support::block_row(start, end, &[5])
    }
}

fn midi_region(id: u64, tick: i64, length: i64) -> EventRow {
    EventRow {
        duration: length,
        ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
    }
}

/// Audio region `id` over bar 1 (2 s at 120 BPM: 96 000 frames at
/// 48 kHz), 48 000 frames into media 5.
fn audio_region(id: u64) -> EventRow {
    let mut r = EventRow::blank(id, 0, EventKindRow::AudioRegion);
    r.duration = BAR;
    r.media = Some(5);
    r.source_offset = 48_000;
    r.frames = 96_000;
    r
}

/// Media 5: 4 s at 48 kHz.
fn media() -> MediaRow {
    MediaRow {
        id: 5,
        name: "kick.wav".into(),
        path: "Audio/kick.caf".into(),
        channels: 1,
        frames: 192_000,
        sample_rate: 48_000,
        origin: MediaOriginRow::Imported,
        original_name: None,
        offline: None,
        uses: 1,
        used_percent: 50.,
        peak: None,
    }
}

// MARK: The edge zones

#[test]
fn edges_hit_within_six_px_and_not_on_the_fade_corners() {
    assert_eq!(EDGE_PX, 6.0);
    let a = axis();
    // Row 0 (y 0-48): the box is x 0-160.
    let midi = region_block(BlockKind::MidiRegion, 0, BAR);
    let at = |b: &BlockRow, x, y| edge_at(b, &a, 0., 48., p(x, y));
    assert_eq!(at(&midi, 1., 30.), Some(Edge::Left));
    assert_eq!(at(&midi, 5.5, 30.), Some(Edge::Left));
    assert_eq!(at(&midi, 6.5, 30.), None, "beyond six points");
    assert_eq!(at(&midi, 80., 30.), None, "the body");
    assert_eq!(at(&midi, 154.5, 30.), Some(Edge::Right));
    assert_eq!(at(&midi, 159., 30.), Some(Edge::Right));
    assert_eq!(at(&midi, 153.5, 30.), None);
    // In the corner band along the top, the fade handles keep their
    // corners; below it the side is the edge.
    let audio = region_block(BlockKind::AudioRegion, 0, BAR);
    assert_eq!(at(&audio, 1., 5.), None);
    assert_eq!(at(&audio, 159., 5.), None);
    assert_eq!(at(&audio, 1., 30.), Some(Edge::Left));
    assert_eq!(at(&audio, 159., 30.), Some(Edge::Right));
    // On another row's height: outside the box.
    assert_eq!(edge_at(&midi, &a, 48., 48., p(1., 30.)), None);
    // Loose events and references have no edges.
    let loose = support::block_row(0, BAR, &[1]);
    assert_eq!(at(&loose, 1., 30.), None);
    let reference = BlockRow {
        kind: BlockKind::Reference,
        ..support::block_row(0, BAR, &[1])
    };
    assert_eq!(at(&reference, 159., 30.), None);
}

// MARK: Drags against the model

/// The tool machine, the canvas's edge and block drags and its frame.
struct Canvas {
    machine: ToolMachine<ArrangementHit>,
    edge: Option<EdgeDragState>,
    drag: Option<BlockDragState>,
    frame: ArrangementFrame,
    own: Option<u64>,
}

impl Canvas {
    fn new() -> Self {
        Canvas {
            machine: ToolMachine::new(),
            edge: None,
            drag: None,
            frame: ArrangementFrame {
                geometry: Geometry::default(),
                axis: axis(),
            },
            own: None,
        }
    }

    fn handle(&mut self, m: &mut DocumentModel, events: Vec<MachineEvent<ArrangementHit>>) {
        let idle = self.edge.is_none() && self.drag.is_none();
        m.edge_drag_events(&mut self.edge, &events, &self.frame);
        m.block_drag_events(&mut self.drag, &events, &self.frame);
        if idle && (self.edge.is_some() || self.drag.is_some()) {
            self.own = m.gesture_serial().or(self.own);
        }
    }

    fn down(&mut self, m: &mut DocumentModel, at: Point) {
        let hit = m.arrange_hit(&self.frame, at);
        let fx = self.machine.down(hit, at, 1, NONE);
        self.handle(m, fx);
    }

    fn drag(&mut self, m: &mut DocumentModel, to: Point) {
        let fx = self.machine.drag(to, NONE);
        self.handle(m, fx);
    }

    fn up(&mut self, m: &mut DocumentModel, at: Point) {
        let fx = self.machine.up(at, NONE);
        self.handle(m, fx);
    }

    /// Escape, as the arrangement runs it.
    fn cancel(&mut self, m: &mut DocumentModel) {
        m.cancel_edge_drag(&mut self.edge);
        m.cancel_block_drag(&mut self.machine, &mut self.drag, self.own, &self.frame);
    }

    /// Press at `from`, move to `to`, release there.
    fn trim(&mut self, m: &mut DocumentModel, from: Point, to: Point) {
        self.down(m, from);
        self.drag(m, to);
        self.up(m, to);
    }
}

/// Chords (31, row 1: y 48-96) holds MIDI region 5 over bar 1 and region
/// 6 over bar 3 (x 320-480), each owning a note; Snap is off.
fn two_regions() -> (Arc<FakeSession>, DocumentModel, Canvas) {
    regions_looping(1)
}

/// [`two_regions`] with region 6 repeating `loops` times (0: Fill).
fn regions_looping(loops: u32) -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    let owned = |id, tick, region| EventRow {
        region: Some(region),
        duration: Q,
        ..EventRow::blank(id, tick, EventKindRow::Note)
    };
    f.set_events(
        3,
        31,
        vec![
            midi_region(5, 0, BAR),
            owned(1, 0, 5),
            EventRow {
                ref_loops: loops,
                ..midi_region(6, 2 * BAR, BAR)
            },
            owned(2, 2 * BAR, 6),
        ],
    );
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| l.snap.enabled = false);
    f.clear_calls();
    (f, m, Canvas::new())
}

fn trim(region: u64, start: i64, length: i64) -> EditCommand {
    EditCommand::Region {
        edit: RegionEdit::Trim {
            region,
            start,
            length,
        },
    }
}

#[test]
fn dragging_a_midi_left_edge_trims_start_and_length() {
    let (f, mut m, mut v) = two_regions();
    // Region 6's left edge (x 320), one quarter (40 points) right.
    v.trim(&mut m, p(322., 80.), p(362., 80.));
    assert_eq!(
        edit_calls(&f),
        ["begin_edit(Trim Region)", "edit_gesture", "end_edit"]
    );
    assert_eq!(
        f.gesture_edits().last(),
        Some(&trim(6, 2 * BAR + Q, BAR - Q))
    );
    assert!(!m.gesture_open());
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Trim Region"));
    // The right edge (x 480), a quarter right: the region grows.
    let (f, mut m, mut v) = two_regions();
    v.trim(&mut m, p(478., 80.), p(518., 80.));
    assert_eq!(f.gesture_edits().last(), Some(&trim(6, 2 * BAR, BAR + Q)));
}

#[test]
fn a_looped_region_trims_too() {
    let (f, mut m, mut v) = regions_looping(0);
    assert_eq!(m.blocks(31)[1].loops, 0);
    v.trim(&mut m, p(478., 80.), p(438., 80.));
    assert_eq!(f.gesture_edits().last(), Some(&trim(6, 2 * BAR, BAR - Q)));
}

#[test]
fn escape_cancels_a_trim_with_no_command() {
    let (f, mut m, mut v) = two_regions();
    v.down(&mut m, p(322., 80.));
    v.drag(&mut m, p(362., 80.));
    assert!(m.gesture_open());
    v.cancel(&mut m);
    assert!(v.edge.is_none());
    assert!(!m.gesture_open());
    // The release after Escape is swallowed: nothing is sent.
    v.up(&mut m, p(362., 80.));
    let calls = edit_calls(&f);
    assert_eq!(
        calls.first().map(String::as_str),
        Some("begin_edit(Trim Region)")
    );
    assert_eq!(calls.last().map(String::as_str), Some("abort_edit"));
    assert!(!calls.iter().any(|c| c == "end_edit"), "{calls:?}");
    assert_eq!(m.snapshot().undo_label, None);
}

#[test]
fn only_the_arrow_trims() {
    let (f, mut m, mut v) = two_regions();
    m.set_tool(Tool::Pencil);
    v.trim(&mut m, p(322., 80.), p(362., 80.));
    assert!(edit_calls(&f).is_empty(), "{:?}", edit_calls(&f));
}

#[test]
fn trim_snaps_when_snap_is_on() {
    let (_, mut m, _) = two_regions();
    let d = m
        .begin_edge_drag(31, 1, Edge::Left, p(322., 80.))
        .expect("an edge drag");
    m.cancel_gesture();
    let to = 2 * BAR + Q + 3_000;
    // Snap off: where the pointer is.
    assert_eq!(
        d.command(to, &off(), &FOUR_FOUR, &Default::default(), 48_000),
        Some(trim(6, to, 3 * BAR - to))
    );
    // On (quarters): the grid line at or before it.
    assert_eq!(
        d.command(
            to,
            &Snap::default(),
            &FOUR_FOUR,
            &Default::default(),
            48_000
        ),
        Some(trim(6, 2 * BAR + Q, BAR - Q))
    );
    // Back on its own place: nothing to send.
    assert_eq!(
        d.command(
            2 * BAR + 100,
            &Snap::default(),
            &FOUR_FOUR,
            &Default::default(),
            48_000
        ),
        None
    );
}

#[test]
fn trim_never_reaches_zero_length() {
    let (_, mut m, _) = two_regions();
    let tempo = Default::default();
    let left = m
        .begin_edge_drag(31, 1, Edge::Left, p(322., 80.))
        .expect("an edge drag");
    m.cancel_gesture();
    for snap in [off(), Snap::default()] {
        assert_eq!(
            left.command(5 * BAR, &snap, &FOUR_FOUR, &tempo, 48_000),
            Some(trim(6, 3 * BAR - 1, 1)),
            "{snap:?}"
        );
    }
    let right = m
        .begin_edge_drag(31, 1, Edge::Right, p(478., 80.))
        .expect("an edge drag");
    m.cancel_gesture();
    for snap in [off(), Snap::default()] {
        assert_eq!(
            right.command(0, &snap, &FOUR_FOUR, &tempo, 48_000),
            Some(trim(6, 2 * BAR, 1)),
            "{snap:?}"
        );
    }
}

/// Groove (30, row 0: y 0-48) holds audio region 7 over bar 1, x 0-160.
fn audio() -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    f.set_blocks(3, 30, vec![]);
    f.set_events(3, 30, vec![audio_region(7)]);
    f.set_media(vec![media()]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| l.snap.enabled = false);
    m.set_zero_crossings(false);
    f.clear_calls();
    (f, m, Canvas::new())
}

fn audio_trim(front_frames: i64, back_frames: i64) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::Trim {
            event: 7,
            front_frames,
            back_frames,
        },
    }
}

#[test]
fn dragging_an_audio_right_edge_sends_audio_trim_in_frames() {
    let (f, mut m, mut v) = audio();
    // A quarter (0.5 s at 120 BPM) to the left: 24 000 frames off the end.
    v.trim(&mut m, p(158., 30.), p(118., 30.));
    assert_eq!(
        edit_calls(&f),
        ["begin_edit(Trim Region)", "edit_gesture", "end_edit"]
    );
    assert_eq!(f.gesture_edits().last(), Some(&audio_trim(0, 24_000)));
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Trim Region"));
    // A quarter to the right: the media has 48 000 frames after the end.
    let (f, mut m, mut v) = audio();
    v.trim(&mut m, p(158., 30.), p(198., 30.));
    assert_eq!(f.gesture_edits().last(), Some(&audio_trim(0, -24_000)));
    // Past the media's end: held to it, as the audio editor holds it.
    let (f, mut m, mut v) = audio();
    v.trim(&mut m, p(158., 30.), p(398., 30.));
    assert_eq!(f.gesture_edits().last(), Some(&audio_trim(0, -48_000)));
}

#[test]
fn dragging_an_audio_left_edge_trims_the_front_in_frames() {
    let (f, mut m, mut v) = audio();
    // A quarter right: 24 000 frames off the front.
    v.trim(&mut m, p(2., 30.), p(42., 30.));
    assert_eq!(f.gesture_edits().last(), Some(&audio_trim(24_000, 0)));
    // Before the sequence start: held to it, and the region starts at 0,
    // so nothing changes.
    let (f, mut m, mut v) = audio();
    v.trim(&mut m, p(2., 30.), p(-60., 30.));
    assert!(f.gesture_edits().is_empty(), "{:?}", f.gesture_edits());
    assert!(!m.gesture_open());
}

#[test]
fn an_audio_trim_converts_through_the_tempo_map() {
    let (_, mut m, _) = audio();
    let d = m
        .begin_edge_drag(30, 0, Edge::Right, p(158., 30.))
        .expect("an edge drag");
    m.cancel_gesture();
    // At 60 BPM a quarter is 1 s: the end a quarter earlier is 48 000
    // frames earlier, from 2 s of region at 120 BPM (4 s at 60 BPM).
    let sixty = core_model::tempo::TempoMap::new(vec![core_model::tempo::TempoPoint::hold(
        core_model::time::Tick::ZERO,
        core_model::tempo::Bpm::whole(60),
    )])
    .unwrap();
    assert_eq!(
        d.command(BAR - Q, &off(), &FOUR_FOUR, &sixty, 48_000),
        Some(audio_trim(0, 96_000 - 3 * 48_000))
    );
    // No rate: nothing to send.
    assert_eq!(d.command(BAR - Q, &off(), &FOUR_FOUR, &sixty, 0), None);
}

// MARK: The cursor

#[test]
fn the_cursor_is_trim_over_an_edge() {
    let (_, m, v) = two_regions();
    let snap = off();
    let at = |x, y, tool| m.arrange_cursor(&v.frame, p(x, y), tool, &snap);
    assert_eq!(at(322., 80., Tool::Arrow), ArrangeCursor::Trim(Edge::Left));
    assert_eq!(at(478., 80., Tool::Arrow), ArrangeCursor::Trim(Edge::Right));
    assert_eq!(at(400., 80., Tool::Arrow), ArrangeCursor::Default);
    assert_eq!(
        at(322., 50., Tool::Arrow),
        ArrangeCursor::Default,
        "the corners"
    );
    assert_eq!(at(322., 80., Tool::Pencil), ArrangeCursor::Default);
    assert_eq!(
        at(250., 80., Tool::Arrow),
        ArrangeCursor::Default,
        "no region"
    );
    // The hit is the edge with any tool.
    assert_eq!(
        m.arrange_hit(&v.frame, p(322., 80.)),
        ArrangementHit::Edge {
            lane: 31,
            index: 1,
            edge: Edge::Left
        }
    );
    assert_eq!(
        m.arrange_hit(&v.frame, p(400., 80.)),
        ArrangementHit::Block { lane: 31, index: 1 }
    );
}

// Fix round 1: regions in the pickup (before tick 0).

/// Song (3) with a one-bar pickup: content plays from −BAR.
fn with_pickup(f: &FakeSession) {
    use vizdaw_app::DocSession as _;
    let mut info = f.sequence_info(3).unwrap();
    info.start_offset = BAR;
    f.set_info(3, info);
}

/// Chords (31, row 1) holds MIDI region 6 over `[−BAR/2, BAR/2)` (x −80
/// to 80 with the view's origin at −BAR/2: x 0-160), owning a pickup note.
fn pickup_midi() -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    with_pickup(&f);
    f.set_events(
        3,
        31,
        vec![
            EventRow {
                ref_loops: 1,
                ..midi_region(6, -BAR / 2, BAR)
            },
            EventRow {
                region: Some(6),
                duration: Q,
                ..EventRow::blank(2, -BAR / 2, EventKindRow::Note)
            },
        ],
    );
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| l.snap.enabled = false);
    f.clear_calls();
    let mut v = Canvas::new();
    v.frame.axis = TimeAxis::new(384., -BAR / 2);
    (f, m, v)
}

#[test]
fn a_pickup_regions_left_edge_dragged_left_keeps_its_pickup() {
    let (f, mut m, mut v) = pickup_midi();
    // A quarter further left: still inside the pickup.
    v.trim(&mut m, p(2., 80.), p(-38., 80.));
    assert_eq!(
        f.gesture_edits().last(),
        Some(&trim(6, -BAR / 2 - Q, BAR + Q))
    );
    // Past the pickup's start: held there.
    let (f, mut m, mut v) = pickup_midi();
    v.trim(&mut m, p(2., 80.), p(-400., 80.));
    assert_eq!(
        f.gesture_edits().last(),
        Some(&trim(6, -BAR, BAR + BAR / 2))
    );
}

#[test]
fn a_pickup_regions_left_edge_dragged_right_trims_normally() {
    let (f, mut m, mut v) = pickup_midi();
    v.trim(&mut m, p(2., 80.), p(42., 80.));
    assert_eq!(
        f.gesture_edits().last(),
        Some(&trim(6, -BAR / 2 + Q, BAR - Q))
    );
}

/// Groove (30, row 0) holds audio region 7 over `[−BAR/2, BAR/2)` (2 s,
/// 96 000 frames, 48 000 into its media), x 0-160 in the view.
fn pickup_audio() -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    with_pickup(&f);
    f.set_blocks(3, 30, vec![]);
    let mut r = audio_region(7);
    r.tick = -BAR / 2;
    f.set_events(3, 30, vec![r]);
    f.set_media(vec![media()]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| l.snap.enabled = false);
    m.set_zero_crossings(false);
    f.clear_calls();
    let mut v = Canvas::new();
    v.frame.axis = TimeAxis::new(384., -BAR / 2);
    (f, m, v)
}

#[test]
fn an_audio_pickup_regions_left_edge_trims_by_the_drag_only() {
    // Right a quarter: 24 000 frames off the front, not the whole pickup.
    let (f, mut m, mut v) = pickup_audio();
    v.trim(&mut m, p(2., 30.), p(42., 30.));
    assert_eq!(f.gesture_edits().last(), Some(&audio_trim(24_000, 0)));
    // Left: the audio editor's room before a region in the pickup is 0,
    // so nothing is trimmed off (never the whole pickup).
    let (f, mut m, mut v) = pickup_audio();
    v.trim(&mut m, p(2., 30.), p(-38., 30.));
    assert!(f.gesture_edits().is_empty(), "{:?}", f.gesture_edits());
}
