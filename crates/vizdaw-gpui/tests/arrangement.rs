//! The arrangement canvas: its tree node and block children, the ruler's
//! click and drag, the playhead, the wheel shared with the track headers,
//! and the zoom buttons, driven through GPUI's test platform with the
//! scripted session.

use std::sync::Arc;
use std::time::Duration;

use core_control::protocol::{RawRequest, RequestId};
use gpui::{
    Entity, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels,
    Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, WindowHandle, point, px,
};
use serde_json::{Map, json};
use vizdaw_app::DocSession;
use vizdaw_app::DocumentStore;
use vizdaw_app::arrangement::{Rect, ZOOM_STEP};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, LightMode, Tool};
use vizdaw_app::testing::{
    FakeSession, JobRequest, ScriptedWave, beat_row, demo_fake, editor_fake, lane_row,
};
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{
    AudioEdit, CrossfadeLengthRow, EditCommand, EventEdit, LaneRef, ReferenceEdit, SequenceEdit,
};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeShapeRow};
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::{MediaOriginRow, MediaRow, OfflineReasonRow, OverviewRows, OverviewStateRow};
use vizdaw_gpui::arrangement::{
    FLATTEN, MAKE_PRIVATE_COPY, MAKE_REFERENCE, OPEN_SEQUENCE, PARAMETERS, RE_POINT_TO,
};
use vizdaw_gpui::control;
use vizdaw_gpui::menus::{self, ItemSpec};
use vizdaw_gpui::region_drawing::{
    BAND, HANDLE, fade_lines, hatch_lines, offline_pill_rect, waveform_bars,
};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

/// One bar of 4/4, in ticks: 160 points at the default zoom.
const BAR: i64 = 61_440;
const RULER: f32 = 22.;

const GROOVE: &str = "MIDI track, Groove, no destination";
const CHORDS: &str = "MIDI track, Chords, no destination";

struct Setup {
    fake: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    let fake = Arc::new(fake);
    let shared = fake.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, window)
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    Setup {
        fake,
        app,
        window,
        cx: vcx,
    }
}

fn events_block(start: i64, end: i64, ids: &[u64]) -> BlockRow {
    BlockRow {
        start,
        end,
        kind: BlockKind::Events,
        events: ids.to_vec(),
        label: None,
        ref_seq: None,
        muted: false,
        region: None,
        loops: 1,
        name: None,
        pattern: false,
    }
}

fn reference_block(start: i64, end: i64, name: &str) -> BlockRow {
    BlockRow {
        start,
        end,
        kind: BlockKind::Reference,
        events: vec![9],
        label: Some(name.into()),
        ref_seq: Some(1),
        muted: false,
        region: None,
        loops: 1,
        name: None,
        pattern: false,
    }
}

/// The demo with a reference to Beat on Groove (bar 2), a two-event block
/// on Chords (bar 1) and one far off to the right.
fn with_blocks() -> FakeSession {
    let f = demo_fake();
    f.set_blocks(3, 30, vec![reference_block(BAR, 2 * BAR, "Beat")]);
    f.set_blocks(
        3,
        31,
        vec![
            events_block(0, BAR, &[1, 2]),
            events_block(500 * BAR, 501 * BAR, &[3]),
        ],
    );
    f
}

impl Setup {
    fn doc(&self) -> vizdaw_app::DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn elements(&mut self) -> Vec<Element> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&mut self, role: &str, label: &str) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn element(&mut self, role: &str, label: &str) -> Element {
        let all = self.elements();
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
    }

    fn children(&mut self, role: &str, label: &str) -> Vec<Element> {
        let group = self.element(role, label);
        self.elements()
            .into_iter()
            .filter(|e| e.path.len() == group.path.len() + 1 && e.path.starts_with(&group.path))
            .collect()
    }

    fn canvas(&mut self) -> Element {
        self.element("group", "Arrangement")
    }

    /// A point `x` points into the canvas, `y` points below its top.
    fn at(&mut self, x: f32, y: f32) -> Point<Pixels> {
        let c = self.canvas().bounds.origin;
        point(c.x + px(x), c.y + px(y))
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.click_at(at);
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    /// A key-down the platform reports as a key repeat.
    fn held(&mut self, k: &'static str) {
        let keystroke = Keystroke::parse(k).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke,
            is_held: true,
            prefer_character_input: false,
        });
        self.cx.run_until_parked();
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
        self.cx
            .simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn release(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn locates(&self) -> Vec<String> {
        self.fake
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("locate("))
            .collect()
    }

    fn time_range(&mut self) -> Option<TickRange> {
        let doc = self.doc();
        self.app.read_with(&self.cx, |a, _| {
            a.store.document(doc).unwrap().selection().time_range
        })
    }

    fn playhead(&mut self) -> Option<f32> {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().playhead_x())
            .unwrap()
    }

    fn ticks_per_point(&mut self) -> f64 {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().axis().ticks_per_point())
            .unwrap()
    }

    fn canvas_focused(&mut self) -> bool {
        self.window
            .update(&mut self.cx, |v, window, cx| {
                v.arrangement().focus_handle().is_focused(window) && window.focused(cx).is_some()
            })
            .unwrap()
    }

    fn scroll(&mut self, at: Point<Pixels>, delta: ScrollDelta, modifiers: Modifiers) {
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta,
            modifiers,
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    fn value(&mut self, role: &str, label: &str) -> Option<String> {
        self.element(role, label).value
    }
}

fn labels(elements: &[Element]) -> Vec<(String, String)> {
    elements
        .iter()
        .map(|e| (e.role.clone(), e.label.clone()))
        .collect()
}

#[gpui::test]
fn the_arrangement_is_in_the_tree_with_its_blocks(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let blocks = s.children("group", "Arrangement");
    // Only the visible blocks, in row order.
    assert_eq!(
        labels(&blocks),
        vec![
            (
                "button".to_string(),
                "Reference to Beat on Groove, bar 2".to_string()
            ),
            (
                "button".to_string(),
                "Block on Chords, bar 1, 2 events".to_string()
            ),
        ]
    );
    // The Chords block: bar 1 of row 1, under the ruler, inset 2.
    let canvas = s.canvas().bounds;
    let chords = &blocks[1].bounds;
    assert_eq!(chords.origin.x, canvas.origin.x);
    assert_eq!(chords.origin.y, canvas.origin.y + px(RULER + 48. + 2.));
    assert_eq!(chords.size.width, px(160.));
    assert_eq!(chords.size.height, px(44.));
    // The canvas's centre is in its body, below the ruler.
    assert!(canvas.center().y > canvas.origin.y + px(RULER));
    // A channel click on it is answered.
    let id = core_control::element::element_id(&s.canvas().path, "group", "Arrangement");
    let mut params = Map::new();
    params.insert("element".into(), json!(id));
    let raw = RawRequest {
        id: RequestId::Num(1),
        cmd: "ui.click".into(),
        params,
    };
    let command = core_control::validate(&raw).expect("a valid request");
    let handled = s.cx.cx.update(|cx| control::handle(&command, cx));
    s.cx.run_until_parked();
    assert!(
        matches!(handled, control::Handled::Reply(Ok(_))),
        "{handled:?}"
    );
    assert!(s.canvas_focused());
    // Scrolled right past bar 501, the far block shows instead.
    let at = s.at(300., 100.);
    s.scroll(
        at,
        ScrollDelta::Pixels(point(px(-160. * 500.), px(0.))),
        Modifiers::none(),
    );
    assert_eq!(
        labels(&s.children("group", "Arrangement")),
        vec![(
            "button".to_string(),
            "Block on Chords, bar 501, 1 event".to_string()
        )]
    );
}

#[gpui::test]
fn the_zoom_buttons_step_by_one_and_a_half(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    assert_eq!(s.ticks_per_point(), 384.);
    s.click("button", "Zoom In");
    assert_eq!(s.ticks_per_point(), 256.);
    s.click("button", "Zoom Out");
    s.click("button", "Zoom Out");
    assert_eq!(s.ticks_per_point(), 576.);
    // The block follows the zoom.
    let chords = s.element("button", "Block on Chords, bar 1, 2 events");
    assert!((f32::from(chords.bounds.size.width) - BAR as f32 / 576.).abs() < 0.01);
}

#[gpui::test]
fn a_ruler_click_locates(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let at = s.at(160., 10.);
    s.click_at(at);
    assert_eq!(s.locates(), vec![format!("locate({BAR})")]);
    assert!(s.canvas_focused(), "a click takes the keyboard");
    // A click below the ruler moves nothing.
    let below = s.at(400., 200.);
    s.click_at(below);
    assert_eq!(s.locates().len(), 1);
}

#[gpui::test]
fn a_click_on_the_arrangement_ends_a_field_edit(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click("textfield", "Position");
    s.keys("7");
    let body = s.at(400., 200.);
    s.click_at(body);
    assert!(
        s.locates().is_empty(),
        "the typed position is not committed"
    );
    assert_eq!(s.value("textfield", "Position").as_deref(), Some("1.1.0"));
    assert!(s.canvas_focused());
    let keys = {
        let doc = s.doc();
        s.app.read_with(&s.cx, |a, _| {
            a.store.document(doc).unwrap().transport_keys_enabled()
        })
    };
    assert!(keys);
    // The keyboard is the window's again: Space plays.
    s.keys("space");
    assert_eq!(s.fake.count("play(3)"), 1);
}

#[gpui::test]
fn a_ruler_drag_selects_a_range(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(40., 10.), s.at(200., 10.));
    s.drag(from, to);
    // Released below the ruler: the range still ends where the pointer is.
    let end = s.at(200., 150.);
    s.release(end);
    assert_eq!(
        s.time_range(),
        Some(TickRange {
            start: BAR / 4,
            end: 5 * BAR / 4
        })
    );
    let lanes: Vec<u64> = {
        let doc = s.doc();
        s.app.read_with(&s.cx, |a, _| {
            a.store
                .document(doc)
                .unwrap()
                .selection()
                .lanes
                .iter()
                .map(|l| l.lane)
                .collect()
        })
    };
    assert_eq!(lanes, vec![30, 31]);
    assert!(s.locates().is_empty(), "a drag is not a click");
    // Edit In and Out show the range.
    assert_eq!(s.value("textfield", "Edit In").as_deref(), Some("1.2.0"));
    assert_eq!(s.value("textfield", "Edit Out").as_deref(), Some("2.2.0"));

    // Escape cancels a drag: the release then does nothing.
    let sets = s.fake.count("set_selection");
    let (from, to) = (s.at(300., 10.), s.at(500., 10.));
    s.drag(from, to);
    s.keys("escape");
    s.release(to);
    assert_eq!(s.fake.count("set_selection"), sets);
    assert!(s.locates().is_empty());

    // A move inside the dead zone is a click.
    let (from, to) = (s.at(160., 10.), s.at(162., 10.));
    s.drag(from, to);
    s.release(to);
    assert_eq!(s.locates(), vec![format!("locate({BAR})")]);
}

/// Swift `ArrangementViewTests.locatingWhileStoppedMovesThePlayhead`.
#[gpui::test]
fn locating_while_stopped_moves_the_playhead(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_transport(|t| t.seq = Some(3));
    let mut s = setup(cx, fake);
    assert_eq!(s.playhead(), Some(0.));
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store.document_mut(doc).unwrap().locate(BAR);
        cx.notify();
    });
    // The next poll reads it.
    s.cx.executor().advance_clock(Duration::from_millis(300));
    s.cx.run_until_parked();
    assert_eq!(s.playhead(), Some(160.));
}

#[gpui::test]
fn the_playhead_shows_only_for_the_shown_sequence(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_transport(|t| t.seq = Some(1));
    let mut s = setup(cx, fake);
    assert_eq!(s.playhead(), None);
}

#[gpui::test]
fn page_follow_moves_the_view_while_playing(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_transport(|t| {
        t.seq = Some(3);
        t.playing = true;
        t.tick = 400 * BAR;
        t.ticks_per_second = 0.;
    });
    let mut s = setup(cx, fake);
    s.cx.executor().advance_clock(Duration::from_millis(40));
    s.cx.run_until_parked();
    let origin = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().axis().origin())
        .unwrap();
    // The playhead sits 16 points in.
    assert_eq!(origin, 400 * BAR - 16 * 384);
    assert_eq!(s.playhead(), Some(16.));
}

#[gpui::test]
fn wheel_scroll_moves_headers_and_canvas_together(cx: &mut TestAppContext) {
    let fake = with_blocks();
    let mut many = vec![lane_row(30, "Groove", false), lane_row(31, "Chords", false)];
    many.extend((0..20).map(|i| lane_row(100 + i, &format!("Track {i}"), false)));
    fake.set_lanes(3, many);
    let mut s = setup(cx, fake);
    let header = s.element("button", CHORDS).bounds;
    let block = s
        .element("button", "Block on Chords, bar 1, 2 events")
        .bounds;
    assert_eq!(header.origin.y, block.origin.y - px(2.), "rows line up");

    // Over the canvas, a trackpad scroll down by 30 points.
    let at = s.at(300., 100.);
    s.scroll(
        at,
        ScrollDelta::Pixels(point(px(0.), px(-30.))),
        Modifiers::none(),
    );
    let header2 = s.element("button", CHORDS).bounds;
    let block2 = s
        .element("button", "Block on Chords, bar 1, 2 events")
        .bounds;
    assert_eq!(header2.origin.y, header.origin.y - px(30.));
    assert_eq!(block2.origin.y, block.origin.y - px(30.));

    // Over the headers, one wheel notch back up (12 points a line).
    let over = s.element("group", "Track Headers").bounds.center();
    s.scroll(over, ScrollDelta::Lines(point(0., 1.)), Modifiers::none());
    let header3 = s.element("button", CHORDS).bounds;
    let block3 = s
        .element("button", "Block on Chords, bar 1, 2 events")
        .bounds;
    assert_eq!(header3.origin.y, header2.origin.y + px(12.));
    assert_eq!(block3.origin.y, block2.origin.y + px(12.));

    // The grip on a header's lower edge lets the wheel through.
    let grip = s.element("slider", "Chords Height").bounds.center();
    s.scroll(
        grip,
        ScrollDelta::Pixels(point(px(0.), px(-10.))),
        Modifiers::none(),
    );
    assert_eq!(
        s.element("button", CHORDS).bounds.origin.y,
        header3.origin.y - px(10.)
    );

    // Never above the first row.
    s.scroll(
        at,
        ScrollDelta::Pixels(point(px(0.), px(500.))),
        Modifiers::none(),
    );
    assert_eq!(s.element("button", CHORDS).bounds, header);

    // Sideways moves the canvas only.
    s.scroll(
        at,
        ScrollDelta::Pixels(point(px(-40.), px(0.))),
        Modifiers::none(),
    );
    let moved = s
        .element("button", "Block on Chords, bar 1, 2 events")
        .bounds;
    assert_eq!(moved.origin.x, block.origin.x - px(40.));
    assert_eq!(s.element("button", CHORDS).bounds, header);

    // With the secondary modifier the wheel zooms about the pointer.
    let pointer = s.at(200., 100.);
    let tick_before = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().axis().tick_at(200.))
        .unwrap();
    let secondary = s.cx.update(|_, cx| Modifiers::secondary_key(cx));
    s.scroll(pointer, ScrollDelta::Lines(point(0., 1.)), secondary);
    assert!((s.ticks_per_point() - 384. / 1.1).abs() < 1e-6);
    let tick_after = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().axis().tick_at(200.))
        .unwrap();
    assert!(
        (tick_after - tick_before).abs() <= 1,
        "{tick_before} {tick_after}"
    );
}

#[gpui::test]
fn the_headers_and_add_row_show_beside_the_canvas(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let headers = s.element("group", "Track Headers").bounds;
    let canvas = s.canvas().bounds;
    // The column, its 1 px line, then the canvas, all from the same top.
    assert_eq!(headers.size.width, px(200.));
    assert_eq!(canvas.origin.x, headers.origin.x + px(201.));
    assert_eq!(canvas.origin.y, headers.origin.y);
    assert_eq!(canvas.size.height, headers.size.height);
    // The first row starts under the ruler, as the canvas's first row.
    let groove = s.element("button", GROOVE).bounds;
    assert_eq!(groove.origin.y, canvas.origin.y + px(RULER));
    let children = labels(&s.children("group", "Track Headers"));
    assert_eq!(
        children.last(),
        Some(&("button".to_string(), "Add Track".to_string()))
    );
    // The transport bar is above, the zoom buttons too.
    let play = s.element("button", "Play").bounds;
    assert!(headers.origin.y >= play.bottom());
    assert!(s.element("button", "Zoom In").bounds.bottom() <= canvas.origin.y);
}

#[gpui::test]
fn a_long_song_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let fake = with_blocks();
    let tracks: Vec<_> = (0..200)
        .map(|i| lane_row(100 + i, &format!("Track {i}"), false))
        .collect();
    fake.set_lanes(3, tracks);
    fake.set_blocks(3, 299, vec![events_block(0, BAR, &[7])]);
    let mut s = setup(cx, fake);
    // At most a window's height of rows (the build never under-counts a
    // canvas that just grew), far fewer than 200.
    let window =
        s.cx.update(|window, _| f32::from(window.viewport_size().height));
    let most = (window / 48.).ceil() as usize + 1;
    let built = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.arrangement().rows_built())
            .unwrap()
    };
    let n = built(&mut s);
    assert!(n > 0 && n <= most, "{n} rows built, {most} at most in view");
    // Scrolled to the end, the last track's block shows; still only a
    // screenful is built.
    let at = s.at(300., 100.);
    s.scroll(
        at,
        ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
        Modifiers::none(),
    );
    assert!(
        s.find("button", "Block on Track 199, bar 1, 1 event")
            .is_some()
    );
    let n = built(&mut s);
    assert!(n > 0 && n <= most, "{n} rows built after the scroll");
}

/// Rows a taller canvas exposes are built in the same frame: a window
/// enlarged after a smaller draw shows the blocks of its new last rows.
#[gpui::test]
fn rows_exposed_by_a_taller_canvas_are_built(cx: &mut TestAppContext) {
    let fake = with_blocks();
    let tracks: Vec<_> = (0..60)
        .map(|i| lane_row(100 + i, &format!("Track {i}"), false))
        .collect();
    fake.set_lanes(3, tracks);
    for i in 0..60 {
        fake.set_blocks(3, 100 + i, vec![events_block(0, BAR, &[i])]);
    }
    let mut s = setup(cx, fake);
    s.cx.simulate_resize(gpui::size(px(1000.), px(300.)));
    s.cx.run_until_parked();
    s.cx.simulate_resize(gpui::size(px(1000.), px(900.)));
    s.cx.run_until_parked();
    let body = f32::from(s.canvas().bounds.size.height) - RULER;
    let last = (body / 48.).ceil() as usize - 1;
    let label = format!("Block on Track {last}, bar 1, 1 event");
    assert!(s.find("button", &label).is_some(), "no {label:?}");
}

// MARK: Block editing (slice 4)

/// The Chords block (bar 1 of row 1) and the Groove reference (bar 2 of
/// row 0), in canvas points; empty space on the Chords row; and below
/// every row.
const ON_CHORDS: (f32, f32) = (50., RULER + 48. + 24.);
const ON_GROOVE: (f32, f32) = (200., RULER + 24.);
const EMPTY_CHORDS: (f32, f32) = (400., RULER + 48. + 24.);
const BELOW_ROWS: (f32, f32) = (400., 200.);
const CHORDS_BLOCK: &str = "Block on Chords, bar 1, 2 events";
const GROOVE_BLOCK: &str = "Reference to Beat on Groove, bar 2";

fn alt() -> Modifiers {
    Modifiers {
        alt: true,
        ..Modifiers::none()
    }
}

fn note(id: u64, tick: i64) -> EventRow {
    EventRow {
        pitch: 60,
        velocity: 0x8000,
        duration: BAR / 4,
        ..EventRow::blank(id, tick, EventKindRow::Note)
    }
}

impl Setup {
    fn pt(&mut self, (x, y): (f32, f32)) -> Point<Pixels> {
        self.at(x, y)
    }

    fn click_with(&mut self, at: (f32, f32), modifiers: Modifiers) {
        let at = self.pt(at);
        self.cx.simulate_click(at, modifiers);
        self.cx.run_until_parked();
    }

    fn double_click(&mut self, at: (f32, f32)) {
        let position = self.pt(at);
        for (count, _) in [(1, ()), (2, ())] {
            self.cx.simulate_event(MouseDownEvent {
                position,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: count,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                position,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: count,
            });
        }
        self.cx.run_until_parked();
    }

    fn right_click(&mut self, at: (f32, f32)) {
        let position = self.pt(at);
        self.cx
            .simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Presses at `from` and moves to `to`, the button held.
    fn press_and_move(&mut self, from: (f32, f32), to: (f32, f32), modifiers: Modifiers) {
        let (from, to) = (self.pt(from), self.pt(to));
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, modifiers);
        self.cx.run_until_parked();
        self.cx
            .simulate_mouse_move(to, Some(MouseButton::Left), modifiers);
        self.cx.run_until_parked();
    }

    fn release_with(&mut self, at: (f32, f32), modifiers: Modifiers) {
        let at = self.pt(at);
        self.cx.simulate_mouse_up(at, MouseButton::Left, modifiers);
        self.cx.run_until_parked();
    }

    fn model<R>(&mut self, f: impl FnOnce(&vizdaw_app::DocumentModel) -> R) -> R {
        let doc = self.doc();
        self.app
            .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn model_mut(&mut self, f: impl FnOnce(&mut vizdaw_app::DocumentModel)) {
        let doc = self.doc();
        self.app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn selection(&mut self) -> SelectionRow {
        self.model(|d| d.selection().clone())
    }

    fn selected_lanes(&mut self) -> Vec<u64> {
        self.selection().lanes.iter().map(|l| l.lane).collect()
    }

    /// The fake's calls of a drag: begins, gesture edits, ends and aborts.
    fn drag_calls(&self) -> Vec<String> {
        self.fake
            .calls()
            .into_iter()
            .filter(|c| {
                c.starts_with("begin_edit") || c.starts_with("edit_gesture") || c.ends_with("_edit")
            })
            .collect()
    }

    fn undo_label(&mut self) -> Option<String> {
        self.model(|d| d.snapshot().undo_label.clone())
    }

    fn status(&mut self) -> Option<String> {
        self.model(|d| d.status().map(String::from))
    }

    fn channel(&mut self, cmd: &str, params: serde_json::Value) -> control::Handled {
        let serde_json::Value::Object(params) = params else {
            panic!("params are an object")
        };
        let raw = RawRequest {
            id: RequestId::Num(1),
            cmd: cmd.into(),
            params,
        };
        let command = core_control::validate(&raw).expect("a valid request");
        let handled = self.cx.cx.update(|cx| control::handle(&command, cx));
        self.cx.run_until_parked();
        handled
    }

    fn channel_ok(&mut self, cmd: &str, params: serde_json::Value) -> serde_json::Value {
        match self.channel(cmd, params) {
            control::Handled::Reply(Ok(v)) => v,
            other => panic!("{cmd} failed: {other:?}"),
        }
    }
}

fn mv(events: &[u64], delta: i64, to_lane: Option<LaneRef>) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Move {
            events: events.to_vec(),
            delta,
            to_lane,
        },
    }
}

const GROOVE_LANE: LaneRef = LaneRef { seq: 3, lane: 30 };

#[gpui::test]
fn a_click_selects_a_block_and_shift_adds(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click_with(ON_CHORDS, Modifiers::none());
    let sel = s.selection();
    assert_eq!(sel.events, vec![1, 2]);
    assert_eq!(s.selected_lanes(), vec![31]);
    assert_eq!(sel.time_range, Some(TickRange { start: 0, end: BAR }));
    // ⇧ adds the Groove reference: its event, its track, the range united.
    s.click_with(ON_GROOVE, Modifiers::shift());
    let sel = s.selection();
    assert_eq!(sel.events, vec![1, 2, 9]);
    assert_eq!(s.selected_lanes(), vec![31, 30]);
    assert_eq!(
        sel.time_range,
        Some(TickRange {
            start: 0,
            end: 2 * BAR
        })
    );
    // A plain click selects only the clicked block.
    s.click_with(ON_GROOVE, Modifiers::none());
    assert_eq!(s.selection().events, vec![9]);
    assert_eq!(s.selected_lanes(), vec![30]);
    assert!(s.drag_calls().is_empty(), "a click is not a drag");
}

/// On a track's row the click focuses the track (its channel strip shows,
/// also for a track with nothing on it); below the rows nothing is left.
#[gpui::test]
fn a_click_on_empty_space_clears_unless_shift(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click_with(ON_CHORDS, Modifiers::none());
    s.click_with(EMPTY_CHORDS, Modifiers::shift());
    assert_eq!(s.selection().events, vec![1, 2], "⇧ keeps the selection");
    s.click_with(EMPTY_CHORDS, Modifiers::none());
    let sel = s.selection();
    assert!(sel.events.is_empty() && sel.time_range.is_none());
    let lanes: Vec<u64> = sel.lanes.iter().map(|l| l.lane).collect();
    assert_eq!(lanes, [31], "the clicked row's track");
    // Below every row too.
    s.click_with(ON_CHORDS, Modifiers::none());
    s.click_with(BELOW_ROWS, Modifiers::none());
    let sel = s.selection();
    assert!(sel.events.is_empty() && sel.lanes.is_empty());
}

/// Exact Mode (slice 10b Task 8): the drag is put back and the
/// document's Select and Modify panel opens on Task "Move" with its amount.
#[gpui::test]
fn an_exact_block_drag_in_the_window_opens_the_panel(cx: &mut TestAppContext) {
    let fake = with_blocks();
    // The block's events, so the request's dragged events are there.
    fake.set_events(3, 31, vec![note(1, 0), note(2, BAR / 2)]);
    let mut s = setup(cx, fake);
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, _| {
        a.store.document_mut(doc).unwrap().set_exact_mode(true);
    });
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    assert_eq!(
        s.drag_calls(),
        ["begin_edit(Move Block)", "edit_gesture", "abort_edit"]
    );
    assert!(s.fake.edits().is_empty(), "no edit was applied");
    assert_eq!(s.undo_label(), None);
    let panels: Vec<_> = s.app.read_with(&s.cx, |a, _| {
        a.windows()
            .iter()
            .filter(|w| w.doc == doc && w.kind == vizdaw_gpui::WindowKind::ModifyPanel)
            .map(|w| w.kind.name())
            .collect()
    });
    assert_eq!(panels, ["modify_panel"]);
    let (task, op) = s.model(|d| {
        let m = d.select_modify();
        (m.task, m.config.modify.op.clone())
    });
    assert_eq!(task.title(), "Move");
    assert!(
        matches!(op, vizdaw_ffi::modify::ModifyRow::Move { delta } if delta > 0),
        "{op:?}"
    );
    assert!(s.model(|d| d.modify_acts_on_dragged_events()));
}

/// A revert that met Busy keeps the drag; the poll's retry puts it back
/// and only then opens the panel, once.
#[gpui::test]
fn a_busy_exact_revert_opens_the_panel_on_the_poll(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_events(3, 31, vec![note(1, 0), note(2, BAR / 2)]);
    let mut s = setup(cx, fake);
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, _| {
        a.store.document_mut(doc).unwrap().set_exact_mode(true);
    });
    s.fake.clear_calls();
    s.fake.fail_next(
        "abort_edit",
        vizdaw_ffi::VizError::Busy {
            message: "busy".into(),
        },
    );
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    let panels = |s: &mut Setup| {
        s.app.read_with(&s.cx, |a, _| {
            a.windows()
                .iter()
                .filter(|w| w.kind == vizdaw_gpui::WindowKind::ModifyPanel)
                .count()
        })
    };
    assert_eq!(panels(&mut s), 0, "no panel over an unreverted document");
    assert!(s.model(|d| d.gesture_open()));
    s.cx.executor().advance_clock(Duration::from_millis(200));
    s.cx.run_until_parked();
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(panels(&mut s), 1);
    assert_eq!(s.fake.count("abort_edit"), 1);
    assert!(s.fake.edits().is_empty());
    assert_eq!(s.undo_label(), None);
}

#[gpui::test]
fn a_drag_moves_a_block_as_one_undo_step(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    // The live preview: the gesture is open and its target applied.
    assert!(s.model(|d| d.gesture_open()));
    assert_eq!(s.drag_calls(), ["begin_edit(Move Block)", "edit_gesture"]);
    let to = s.pt((310., ON_CHORDS.1));
    s.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    s.cx.run_until_parked();
    s.release_with((310., ON_CHORDS.1), Modifiers::none());
    let calls = s.drag_calls();
    assert_eq!(calls.first().unwrap(), "begin_edit(Move Block)");
    assert_eq!(calls.last().unwrap(), "end_edit");
    assert_eq!(calls.iter().filter(|c| c.starts_with("begin")).count(), 1);
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.undo_label().as_deref(), Some("Move Block"));
    let Some(EditCommand::Event {
        edit:
            EventEdit::Move {
                events,
                delta,
                to_lane,
            },
    }) = s.fake.gesture_edits().last().cloned()
    else {
        panic!("expected a move: {:?}", s.fake.gesture_edits());
    };
    assert_eq!(events, vec![1, 2]);
    assert!(delta > 0);
    assert_eq!(to_lane, None);
    // The selection is not changed by a drag.
    assert!(s.selection().events.is_empty());
}

#[gpui::test]
fn an_option_drag_copies(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_events(3, 31, vec![note(1, 0), note(2, BAR / 4)]);
    let mut s = setup(cx, fake);
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (300., ON_GROOVE.1), alt());
    s.release_with((300., ON_GROOVE.1), alt());
    assert_eq!(
        s.drag_calls(),
        ["begin_edit(Copy Block)", "edit_gesture", "end_edit"]
    );
    assert_eq!(s.undo_label().as_deref(), Some("Copy Block"));
    let Some(EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }) = s.fake.gesture_edits().last().cloned()
    else {
        panic!("expected an insert: {:?}", s.fake.gesture_edits());
    };
    assert_eq!((seq, lane), (3, 30));
    assert_eq!(events.len(), 2);
    assert!(events[0].tick > 0 && events[1].tick - events[0].tick == BAR / 4);
}

#[gpui::test]
fn a_drag_onto_another_track_merges(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (ON_CHORDS.0, ON_GROOVE.1), Modifiers::none());
    s.release_with((ON_CHORDS.0, ON_GROOVE.1), Modifiers::none());
    assert_eq!(
        s.drag_calls(),
        ["begin_edit(Move Block)", "edit_gesture", "end_edit"]
    );
    assert_eq!(s.fake.gesture_edits(), [mv(&[1, 2], 0, Some(GROOVE_LANE))]);
}

#[gpui::test]
fn escape_mid_drag_leaves_the_song_unchanged(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.keys("escape");
    assert!(!s.model(|d| d.gesture_open()));
    // The matching mouse-up (and moves before it) are swallowed.
    let to = s.pt((350., ON_CHORDS.1));
    s.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    s.release_with((350., ON_CHORDS.1), Modifiers::none());
    assert_eq!(
        s.drag_calls(),
        ["begin_edit(Move Block)", "edit_gesture", "abort_edit"]
    );
    assert_eq!(s.undo_label(), None);
    assert!(s.selection().events.is_empty(), "nor is it a click");
}

#[gpui::test]
fn the_eraser_deletes_the_clicked_block(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click("button", "Eraser");
    assert_eq!(s.model(|d| d.tool()), Tool::Eraser);
    let mut next = s.fake.snap();
    next.version += 1;
    next.undo_label = Some("Delete Events".into());
    s.fake.bump(next);
    s.click_with(ON_CHORDS, Modifiers::none());
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![1, 2] }
        })
    );
    assert_eq!(s.undo_label().as_deref(), Some("Delete Events"));
    // The eraser does not drag.
    s.fake.clear_calls();
    s.press_and_move(ON_GROOVE, (400., ON_GROOVE.1), Modifiers::none());
    s.release_with((400., ON_GROOVE.1), Modifiers::none());
    assert!(s.drag_calls().is_empty());
    // A refusal is the model's status.
    s.fake.set_edit_error(Some(vizdaw_ffi::VizError::Model {
        message: "the events are locked".into(),
    }));
    s.click_with(ON_CHORDS, Modifiers::none());
    assert_eq!(s.status().as_deref(), Some("the events are locked"));
}

#[gpui::test]
fn a_pencil_click_opens_the_roll(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click("button", "Pencil");
    assert_eq!(s.model(|d| d.tool()), Tool::Pencil);
    assert!(s.element("button", "Pencil").selected);
    // Empty space in bar 3 of Chords: the track's roll opens there.
    s.click_with(EMPTY_CHORDS, Modifiers::none());
    let detail = s.model(|d| d.layout().detail.clone()).expect("a detail");
    let target = EditorTarget::Lane { seq: 3, lane: 31 };
    assert_eq!(detail.kind, DetailEditorKind::PianoRoll);
    assert_eq!(detail.target, target);
    assert_eq!(s.model(|d| d.tool()), Tool::Pencil);
    assert_eq!(s.selected_lanes(), vec![31]);
    assert!(s.selection().events.is_empty());
    let reveal = s.model(|d| d.piano_roll().reveal()).expect("a reveal");
    assert_eq!(reveal.target, target);
    assert_eq!(reveal.tick, 2 * BAR);
    // On a block it opens too (the block's track, the clicked bar), and
    // asks to scroll again.
    s.click_with(ON_CHORDS, Modifiers::none());
    let again = s.model(|d| d.piano_roll().reveal()).expect("a reveal");
    assert_eq!(again.tick, 0);
    assert!(again.serial > reveal.serial);
    // A pencil press-drag on a block does not drag it (Swift drags with
    // the arrow only).
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    assert!(s.drag_calls().is_empty(), "{:?}", s.fake.calls());
    // Below the rows the click is an ordinary one: the selection clears.
    s.click_with(BELOW_ROWS, Modifiers::none());
    assert!(s.selected_lanes().is_empty());
    s.click("button", "Arrow");
    assert_eq!(s.model(|d| d.tool()), Tool::Arrow);
}

#[gpui::test]
fn a_pencil_click_on_an_audio_track_does_nothing(cx: &mut TestAppContext) {
    let fake = with_blocks();
    let mut audio = lane_row(31, "Chords", false);
    audio.kind = vizdaw_ffi::tracks::TrackKindRow::Audio;
    fake.set_lanes(3, vec![lane_row(30, "Groove", false), audio]);
    let mut s = setup(cx, fake);
    s.click("button", "Pencil");
    s.click_with(EMPTY_CHORDS, Modifiers::none());
    assert!(s.model(|d| d.layout().detail.is_none()));
    assert!(s.model(|d| d.piano_roll().reveal()).is_none());
    // The click falls through: a block click selects it.
    s.click_with(ON_CHORDS, Modifiers::none());
    assert!(s.model(|d| d.layout().detail.is_none()));
    assert_eq!(s.selection().events, vec![1, 2]);
    assert_eq!(s.selected_lanes(), vec![31]);
    assert_eq!(s.model(|d| d.tool()), Tool::Pencil);
}

#[gpui::test]
fn double_click_opens_the_last_used_editor(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    // At first the last-used editor is the Piano Roll.
    s.double_click(ON_CHORDS);
    let detail = s.model(|d| d.layout().detail.clone()).expect("a detail");
    let block = EditorTarget::Block {
        seq: 3,
        lane: 31,
        start: 0,
        end: BAR,
    };
    assert_eq!(detail.kind, DetailEditorKind::PianoRoll);
    assert_eq!(detail.target, block);
    let e = s.channel_ok("state.get", json!({"target": "editor"}));
    assert_eq!(
        e["detail"],
        json!({"kind": "piano_roll", "seq": 3, "lane": 31, "start": 0, "end": BAR})
    );
    // Once the List is used, a double-click opens the List.
    s.channel_ok("command.run", json!({"id": "editors.list"}));
    assert_eq!(s.model(|d| d.layout().last_kind), DetailEditorKind::List);
    s.channel_ok("command.run", json!({"id": "editors.close_detail"}));
    s.double_click(ON_CHORDS);
    let detail = s.model(|d| d.layout().detail.clone()).expect("a detail");
    assert_eq!(detail.kind, DetailEditorKind::List);
    assert_eq!(detail.target, block);
}

#[gpui::test]
fn the_block_menu_opens_the_list_and_deletes(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    assert!(s.find("menuitem", "Open in List").is_none());
    s.right_click(ON_CHORDS);
    // An unselected block is selected first.
    assert_eq!(s.selection().events, vec![1, 2]);
    let items: Vec<String> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .map(|e| e.label)
        .collect();
    assert_eq!(
        items,
        [
            "Open in Piano Roll",
            "Open in List",
            "Make Reference",
            "Takes",
            "Delete"
        ]
    );
    s.click("menuitem", "Open in List");
    assert!(s.find("menuitem", "Open in List").is_none(), "it closes");
    let detail = s.model(|d| d.layout().detail.clone()).expect("a detail");
    assert_eq!(detail.kind, DetailEditorKind::List);
    assert_eq!(
        detail.target,
        EditorTarget::Block {
            seq: 3,
            lane: 31,
            start: 0,
            end: BAR
        }
    );
    // A selected block keeps the selection it is part of.
    s.click_with(ON_GROOVE, Modifiers::shift());
    s.right_click(ON_CHORDS);
    assert_eq!(s.selection().events, vec![1, 2, 9]);
    // Escape closes the menu without acting.
    s.keys("escape");
    assert!(s.find("menuitem", "Delete").is_none());
    s.right_click(ON_CHORDS);
    s.click("menuitem", "Delete");
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![1, 2] }
        })
    );
    // On empty space there is no menu.
    s.right_click(EMPTY_CHORDS);
    assert!(s.find("menuitem", "Delete").is_none());
    // A reference's items are `a_reference_blocks_menu_offers_swifts_items`.
    s.right_click(ON_GROOVE);
    let items: Vec<String> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .map(|e| e.label)
        .collect();
    assert_eq!(items[0], OPEN_SEQUENCE);
    assert_eq!(items.last().map(String::as_str), Some("Delete"));
}

#[gpui::test]
fn the_block_menu_opens_the_piano_roll(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_layout(Some(r#"{"lastKind":"list"}"#));
    let mut s = setup(cx, fake);
    s.right_click(ON_CHORDS);
    s.click("menuitem", "Open in Piano Roll");
    assert!(
        s.find("menuitem", "Open in Piano Roll").is_none(),
        "it closes"
    );
    let detail = s.model(|d| d.layout().detail.clone()).expect("a detail");
    assert_eq!(detail.kind, DetailEditorKind::PianoRoll);
    assert_eq!(
        detail.target,
        EditorTarget::Block {
            seq: 3,
            lane: 31,
            start: 0,
            end: BAR
        }
    );
    // It becomes the last-used editor.
    assert_eq!(
        s.model(|d| d.layout().last_kind),
        DetailEditorKind::PianoRoll
    );
    assert!(s.find("group", "Piano Roll").is_some());
}

#[gpui::test]
fn g_toggles_snap_and_the_menu_shows_it(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let snap_item = |s: &mut Setup| {
        let doc = s.doc();
        let m = s.app.read_with(&s.cx, |a, _| {
            menus::menu_model(a.store.document(doc), a.keys.keymap())
        });
        let editors = m
            .menus
            .iter()
            .find(|m| m.title == "Editors")
            .expect("an Editors menu")
            .clone();
        editors
            .items
            .into_iter()
            .find_map(|i| match i {
                ItemSpec::Command {
                    id: "editors.snap",
                    title,
                    keys,
                    enabled,
                    checked,
                } => Some((title, keys, enabled, checked)),
                _ => None,
            })
            .expect("Snap to Grid")
    };
    assert_eq!(
        snap_item(&mut s),
        ("Snap to Grid".into(), Some("G".into()), true, Some(true))
    );
    assert_eq!(s.value("button", "Snap").as_deref(), Some("on"));
    s.keys("g");
    assert!(!s.model(|d| d.layout().snap.enabled));
    assert_eq!(snap_item(&mut s).3, Some(false));
    assert_eq!(s.value("button", "Snap").as_deref(), Some("off"));
    // The menu item runs it too.
    s.window
        .update(&mut s.cx, |_, window, cx| {
            window.dispatch_action(menus::action_for("editors.snap"), cx)
        })
        .unwrap();
    s.cx.run_until_parked();
    assert!(s.model(|d| d.layout().snap.enabled));
    // And the channel, with `on`.
    s.channel_ok(
        "command.run",
        json!({"id": "editors.snap", "params": {"on": false}}),
    );
    assert!(!s.model(|d| d.layout().snap.enabled));
    let e = s.channel_ok("state.get", json!({"target": "editor"}));
    assert_eq!(e["snap"], json!({"enabled": false, "division": "quarter"}));
    // The tool bar's toggle and division menu.
    s.click("button", "Snap");
    assert!(s.model(|d| d.layout().snap.enabled));
    s.click("button", "1/4");
    let items: Vec<String> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .map(|e| e.label)
        .collect();
    assert_eq!(
        items,
        [
            "Bar", "1/2", "1/4", "1/8", "1/16", "1/32", "Triplet", "Dotted"
        ]
    );
    s.click("menuitem", "1/8");
    assert_eq!(
        s.model(|d| d.layout().snap.division),
        vizdaw_app::editor::Division::Eighth
    );
    s.click("button", "1/8");
    assert_eq!(s.value("menuitem", "Triplet").as_deref(), Some("off"));
    s.click("menuitem", "Triplet");
    assert!(s.model(|d| d.layout().snap.triplet));
}

#[gpui::test]
fn a_snapped_drag_lands_on_the_grid(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    // 250 points at 384 ticks a point: 96 000 ticks, which snaps (1/4) to
    // 92 160 (bar 2, beat 3).
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&mv(&[1, 2], 92_160, None))
    );
    // Snap off: the raw distance.
    s.keys("g");
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&mv(&[1, 2], 96_000, None))
    );
}

#[gpui::test]
fn selected_blocks_are_selected_in_the_tree(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    assert!(!s.element("button", CHORDS_BLOCK).selected);
    s.click_with(ON_CHORDS, Modifiers::none());
    assert!(s.element("button", CHORDS_BLOCK).selected);
    assert!(!s.element("button", GROOVE_BLOCK).selected);
    assert!(s.element("button", "Arrow").selected);
    assert!(!s.element("button", "Eraser").selected);
    let tree = s
        .window
        .read_with(&s.cx, |v, _| v.registry().borrow().tree())
        .unwrap();
    let node = |label: &str| {
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["label"] == label)
            .cloned()
            .unwrap()
    };
    assert_eq!(node(CHORDS_BLOCK)["selected"], json!(true));
    assert_eq!(node(GROOVE_BLOCK).get("selected"), None);
}

#[gpui::test]
fn undo_is_refused_while_a_drag_is_open(cx: &mut TestAppContext) {
    let fake = with_blocks();
    let mut done = fake.snap();
    done.version += 1;
    done.undo_label = Some("New MIDI Track".into());
    fake.bump(done);
    let mut s = setup(cx, fake);
    s.channel_ok("command.run", json!({"id": "track.new_midi"}));
    assert!(s.model(|d| d.can_undo()));
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.keys(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(s.status().as_deref(), Some("Finish the drag first."));
    match s.channel("command.run", json!({"id": "edit.undo"})) {
        control::Handled::Reply(Err(e)) => {
            assert_eq!(e.code, core_control::ErrorCode::Unavailable);
            assert_eq!(e.message, "Finish the drag first.");
        }
        other => panic!("undo ran: {other:?}"),
    }
    assert_eq!(s.fake.count("undo"), 0);
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    assert_eq!(s.undo_label().as_deref(), Some("Move Block"));
}

#[gpui::test]
fn a_block_drag_near_the_edge_scrolls_and_the_block_follows(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let width = f32::from(s.canvas().bounds.size.width);
    let edge = (width - 4., ON_CHORDS.1);
    s.press_and_move(ON_CHORDS, edge, Modifiers::none());
    let first = match s.fake.gesture_edits().last().cloned() {
        Some(EditCommand::Event {
            edit: EventEdit::Move { delta, .. },
        }) => delta,
        other => panic!("expected a move, got {other:?}"),
    };
    s.cx.executor().advance_clock(Duration::from_millis(200));
    s.cx.run_until_parked();
    let origin = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().axis().origin())
        .unwrap();
    assert!(origin > 0, "the view scrolled");
    let later = match s.fake.gesture_edits().last().cloned() {
        Some(EditCommand::Event {
            edit: EventEdit::Move { delta, .. },
        }) => delta,
        other => panic!("expected a move, got {other:?}"),
    };
    assert!(later > first, "the block follows: {first} then {later}");
    s.release_with(edge, Modifiers::none());
    assert!(!s.model(|d| d.gesture_open()));
    // The release ended the scrolling.
    let after = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().axis().origin())
        .unwrap();
    s.cx.executor().advance_clock(Duration::from_millis(200));
    s.cx.run_until_parked();
    let again = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().axis().origin())
        .unwrap();
    assert_eq!(after, again);
}

// MARK: Review round 1

fn busy() -> vizdaw_ffi::VizError {
    vizdaw_ffi::VizError::Busy {
        message: "busy".into(),
    }
}

/// Drags the Chords block and releases it with the final `end_edit`
/// meeting Busy: the drag waits for the timer's tick.
fn release_on_busy(s: &mut Setup) {
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.fake.fail_next("end_edit", busy());
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    assert!(s.model(|d| d.gesture().is_some_and(|g| g.finishing)));
}

#[gpui::test]
fn a_released_drag_pending_on_busy_survives_deactivation(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    release_on_busy(&mut s);
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(
        !s.fake.calls().iter().any(|c| c == "abort_edit"),
        "{:?}",
        s.fake.calls()
    );
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, _| {
        a.store.document_mut(doc).unwrap().tick();
    });
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.undo_label().as_deref(), Some("Move Block"));
}

#[gpui::test]
fn deactivation_mid_drag_cancels_it(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.fake.clear_calls();
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.drag_calls().last().unwrap(), "abort_edit");
}

#[gpui::test]
fn escape_aborts_a_released_drag_pending_on_busy(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.fake.clear_calls();
    release_on_busy(&mut s);
    s.keys("escape");
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.drag_calls().last().unwrap(), "abort_edit");
    assert!(!s.drag_calls().iter().any(|c| c == "end_edit"));
    assert_eq!(s.undo_label(), None);
}

#[gpui::test]
fn a_held_escape_does_nothing_more(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    release_on_busy(&mut s);
    s.held("escape");
    assert!(s.model(|d| d.gesture().is_some_and(|g| g.finishing)));
    s.keys("escape");
    assert!(!s.model(|d| d.gesture_open()));
    // The same for a menu.
    s.right_click(ON_CHORDS);
    assert!(s.find("menuitem", "Delete").is_some());
    s.held("escape");
    assert!(s.find("menuitem", "Delete").is_some(), "a repeat keeps it");
    s.keys("escape");
    assert!(s.find("menuitem", "Delete").is_none());
}

#[gpui::test]
fn a_double_click_keeps_the_saved_last_editor(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_layout(Some(r#"{"lastKind":"list"}"#));
    let mut s = setup(cx, fake);
    s.double_click(ON_CHORDS);
    assert_eq!(
        s.model(|d| d.layout().detail.as_ref().map(|d| d.kind)),
        Some(DetailEditorKind::List)
    );
    assert_eq!(s.model(|d| d.layout().last_kind), DetailEditorKind::List);
    let path = std::env::temp_dir().join("vizdaw-last-kind.vizdaw");
    s.channel_ok(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": path.to_string_lossy()}}),
    );
    let saved: serde_json::Value =
        serde_json::from_str(&s.fake.layout().expect("a stored layout")).unwrap();
    assert_eq!(saved["lastKind"], "list");
}

// ---------------------------------------------------------------------
// Audio regions' waveforms (plan 8c Task 4)

fn rows(ch: u16, min: &[f32], max: &[f32]) -> OverviewRows {
    OverviewRows {
        state: OverviewStateRow::Ready,
        channels: ch,
        columns: (min.len() / usize::from(ch.max(1))) as u32,
        min: min.to_vec(),
        max: max.to_vec(),
    }
}

fn r(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// Swift `WaveformGeometryTests.barsSpanEachColumnsMinToMax`.
#[test]
fn bars_span_each_columns_min_to_max() {
    let b = waveform_bars(
        &rows(1, &[-1., -0.5, 0., 0.5], &[1., 0.5, 0., 1.]),
        r(0., 0., 40., 20.),
    );
    assert_eq!(
        b,
        vec![
            r(0., 0., 10., 20.),
            r(10., 5., 10., 10.),
            r(20., 10., 10., 0.5),
            r(30., 0., 10., 5.),
        ],
        "silence is a hairline"
    );
}

/// Swift `channelsStackAndOversClip`.
#[test]
fn channels_stack_and_overs_clip() {
    let b = waveform_bars(&rows(2, &[-0.5, -3.], &[0.5, 2.]), r(0., 0., 10., 40.));
    assert_eq!(b, vec![r(0., 5., 10., 10.), r(0., 20., 10., 20.)]);
}

/// Swift `degenerateRowsDrawNothing` (Review Focus 5).
#[test]
fn degenerate_rows_draw_nothing() {
    let rect = r(0., 0., 10., 10.);
    assert!(waveform_bars(&rows(1, &[], &[]), rect).is_empty());
    let short = OverviewRows {
        columns: 4,
        ..rows(1, &[0.], &[0.])
    };
    assert!(waveform_bars(&short, rect).is_empty());
    let none = OverviewRows {
        channels: 0,
        ..rows(1, &[0.], &[0.])
    };
    assert!(waveform_bars(&none, rect).is_empty());
    assert!(waveform_bars(&rows(1, &[0.], &[0.]), r(0., 0., 0., 10.)).is_empty());
    let nan = waveform_bars(
        &rows(
            1,
            &[f32::NAN, f32::NEG_INFINITY],
            &[f32::INFINITY, f32::NAN],
        ),
        r(0., 0., 20., 10.),
    );
    assert_eq!(nan.len(), 2);
    assert!(
        nan.iter()
            .all(|b| b.y.is_finite() && b.height.is_finite() && b.height >= 0.5)
    );
    let many = waveform_bars(&rows(1, &[0.; 8192], &[0.1; 8192]), rect);
    assert_eq!(many.len(), 8192);
}

/// The hatching covers the region; the pill clears the gain band and
/// the fade in, or does not show without room; the fade lines.
#[test]
fn hatch_pill_and_fade_lines() {
    let rect = r(30., 2., 120., 40.);
    let lines = hatch_lines(rect);
    assert_eq!(lines.first().unwrap().0.x, rect.x - rect.height);
    assert!(lines.iter().all(|(a, _)| a.x < rect.max_x()));
    let mut e = EventRow::blank(1, 0, EventKindRow::AudioRegion);
    e.frames = 1000;
    let pill = offline_pill_rect(&e, rect, 30., 12.).unwrap();
    assert_eq!((pill.x, pill.y), (rect.x + 4., rect.y + BAND + 2.));
    e.fade_in.length = 250;
    let after = offline_pill_rect(&e, rect, 30., 12.).unwrap();
    assert_eq!(after.x, rect.x + 30. + HANDLE / 2. + 2.);
    assert!(offline_pill_rect(&e, r(0., 0., 30., 40.), 30., 12.).is_none());
    assert_eq!(fade_lines(&e, rect).len(), 1);
    e.crossfade = true;
    e.fade_out.length = 100;
    assert_eq!(fade_lines(&e, rect).len(), 3, "the X and the fade out");
}

const VOX: u64 = 40;
const KICK: u64 = 7;

fn audio_region(id: u64, tick: i64, duration: i64, media: u64) -> EventRow {
    let mut e = EventRow::blank(id, tick, EventKindRow::AudioRegion);
    e.duration = duration;
    e.media = Some(media);
    e.frames = 96_000;
    e
}

fn media_row(id: u64, offline: Option<OfflineReasonRow>) -> MediaRow {
    MediaRow {
        id,
        name: "kick.wav".into(),
        path: "Audio/kick.caf".into(),
        channels: 1,
        frames: 96_000,
        sample_rate: 48_000,
        origin: MediaOriginRow::Imported,
        original_name: None,
        offline,
        uses: 1,
        used_percent: 100.,
        peak: None,
    }
}

/// The demo with an audio track Vox (row 2) holding region 7 over bar 1
/// on media 5.
fn with_region(offline: Option<OfflineReasonRow>) -> FakeSession {
    let f = demo_fake();
    let mut lanes = f.lanes(3).unwrap();
    let mut vox = lane_row(VOX, "Vox", false);
    vox.audio_out = Some(7);
    lanes.push(vox);
    f.set_lanes(3, lanes);
    f.set_blocks(3, VOX, vec![events_block(0, BAR, &[KICK])]);
    f.set_events(3, VOX, vec![audio_region(KICK, 0, BAR, 5)]);
    f.set_media(vec![media_row(5, offline)]);
    f
}

const KICK_LABEL: &str = "Region kick.wav on Vox, bar 1, gain 0.0 dB";

impl Setup {
    /// The stopped poll (every 250 ms) runs the idle tick, then the
    /// window draws.
    fn tick(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(300));
        self.cx.run_until_parked();
    }

    /// Draws the window again, `n` times.
    fn redraw(&mut self, n: usize) {
        for _ in 0..n {
            self.window
                .update(&mut self.cx, |_, _, cx| cx.notify())
                .unwrap();
            self.cx.run_until_parked();
        }
    }
}

/// An audio region is in the tree after its block, labelled as Swift
/// labels it, its value the waveform's state: `pending` until the core
/// has the overview, `ready` after the news and the read. Render reads
/// nothing: frames make no `region_waveform` call.
#[gpui::test]
fn an_audio_regions_waveform_goes_from_pending_to_ready(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    let kids = s.children("group", "Arrangement");
    let at = kids
        .iter()
        .position(|e| e.label == KICK_LABEL)
        .unwrap_or_else(|| panic!("no region in {:#?}", labels(&kids)));
    // Its box comes first: an audio region's own block (midi-regions
    // Task 9).
    assert_eq!(kids[at - 1].label, "Audio region on Vox, bar 1");
    assert_eq!(s.value("button", KICK_LABEL).as_deref(), Some("pending"));
    let region = s.element("button", KICK_LABEL);
    let canvas = s.canvas().bounds;
    assert_eq!(
        region.bounds.origin.y,
        canvas.origin.y + px(RULER + 96. + 3.)
    );
    assert_eq!(region.bounds.size.width, px(160.));
    let asks = s.fake.region_waveform_asks();
    assert_eq!(asks, vec![(KICK, 0, BAR, 160)], "the visible ticks, once");
    // Asked again only after the news.
    s.redraw(3);
    assert_eq!(s.fake.count("region_waveform"), 1, "no busy loop");
    s.fake.set_region_waveform(
        KICK,
        ScriptedWave {
            state: OverviewStateRow::Ready,
            channels: 1,
            min: -0.5,
            max: 0.5,
        },
    );
    s.fake.set_idle_overviews_changed();
    s.tick();
    assert_eq!(s.value("button", KICK_LABEL).as_deref(), Some("ready"));
    let calls = s.fake.count("region_waveform");
    assert_eq!(calls, 2);
    s.redraw(3);
    assert_eq!(s.fake.count("region_waveform"), calls, "render reads none");
    // (The test platform runs background tasks on its one thread; the
    // model tests show the reads run off the calling thread.)
}

/// The painted quads that lie inside `b` (window points).
fn painted_in(s: &mut Setup, b: gpui::Bounds<Pixels>) -> Vec<gpui::Quad> {
    s.cx.update(|window, _| {
        let b = b.scale(window.scale_factor());
        window
            .painted_quads()
            .into_iter()
            .filter(|q| b.intersect(&q.bounds) == q.bounds)
            .collect()
    })
}

/// A region takes its track's strip colour with Show channel colour bars
/// off (Swift `LaneHeaderView.swift:21`: the bars go, the tints stay):
/// Vox's block and region in the arrangement, and the region in the
/// Audio Editor, are filled with `region_fill_of` its red. The header's
/// bar shows with the bars on only.
#[gpui::test]
fn tints_show_with_colour_bars_off(cx: &mut TestAppContext) {
    use gpui::{Background, Hsla};
    use vizdaw_ffi::mixer::{StripKindRow, SwatchRow};
    use vizdaw_gpui::arrangement::colors::region_fill_of;
    use vizdaw_gpui::strip_palette::{Bar, tokens};
    let f = with_region(None);
    // The region's box is the region's window (slice midi-regions Task 9).
    f.edit_mixer(|m| {
        let mut vox =
            vizdaw_app::testing::strip_row(70, "Vox", StripKindRow::AudioPath { path: 7 });
        vox.colour = Some(SwatchRow::Red);
        m.strips.push(vox);
    });
    let mut s = setup(cx, f);
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store.mixer(doc);
        a.set_colour_bars(false, cx);
    });
    s.cx.run_until_parked();
    let red = Bar::Swatch(SwatchRow::Red);
    let tint = Background::from(region_fill_of(Some(red)));
    let bar = Background::from(Hsla::from(tokens().resolve(red)));
    assert_ne!(tint, Background::from(region_fill_of(None)));
    let has = |quads: &[gpui::Quad], b: Background| quads.iter().any(|q| q.background == b);
    for on in [false, true] {
        let block = s.element("button", "Audio region on Vox, bar 1").bounds;
        let region = s.element("button", KICK_LABEL).bounds;
        let in_block = painted_in(&mut s, block.dilate(px(1.)));
        let in_region = painted_in(&mut s, region.dilate(px(1.)));
        assert!(has(&in_block, tint), "bars {on}: the block's fill");
        assert!(has(&in_region, tint), "bars {on}: the region's fill");
        let untinted = Background::from(region_fill_of(None));
        assert!(!has(&in_block, untinted), "bars {on}: untinted");
        let headers = s.element("group", "Track Headers").bounds;
        assert_eq!(
            has(&painted_in(&mut s, headers), bar),
            on,
            "the header's bar"
        );
        s.app.update(&mut s.cx, |a, cx| a.set_colour_bars(true, cx));
        s.cx.run_until_parked();
    }
    // The Audio Editor (⌘5) on the region, bars off.
    s.app
        .update(&mut s.cx, |a, cx| a.set_colour_bars(false, cx));
    s.model_mut(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 360.));
    s.keys("secondary-5");
    s.model_mut(|d| {
        d.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![],
            events: vec![KICK],
        })
    });
    let pane = s.element("group", "Audio Editor Pane").bounds;
    assert!(
        has(&painted_in(&mut s, pane), tint),
        "the Audio Editor's region"
    );
}

/// An offline region reads `offline`, says so in its label and is never
/// asked for.
#[gpui::test]
fn an_offline_region_is_never_asked(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(Some(OfflineReasonRow::Missing)));
    let label = format!("{KICK_LABEL}, offline");
    assert_eq!(s.value("button", &label).as_deref(), Some("offline"));
    s.redraw(2);
    s.tick();
    assert_eq!(s.fake.count("region_waveform"), 0);
}

/// A zoom change asks again at the new ticks per point.
#[gpui::test]
fn a_zoom_asks_again(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    assert_eq!(s.fake.count("region_waveform"), 1);
    s.click("button", vizdaw_gpui::arrangement::ZOOM_IN);
    let tpp = s.ticks_per_point();
    let asks = s.fake.region_waveform_asks();
    assert_eq!(asks.len(), 2, "{asks:?}");
    assert_eq!(asks[1].3, (BAR as f64 / tpp).ceil() as u32);
}

// ---------------------------------------------------------------------
// The take drawn while it records (plan 8c Task 5)

use vizdaw_ffi::edit::LaneInputRow;
use vizdaw_gpui::RunCommand;
use vizdaw_gpui::arrangement::{DrawnWave, RECORDING_TAKE};

/// The demo with Vox (row 2) armed on mono input 1, recording.
fn armed_vox(cx: &mut TestAppContext) -> Setup {
    let f = demo_fake();
    let mut lanes = f.lanes(3).unwrap();
    let mut vox = lane_row(VOX, "Vox", false);
    vox.audio_out = Some(7);
    vox.arm = true;
    vox.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: false,
        return_of: None,
    });
    lanes.push(vox);
    f.set_lanes(3, lanes);
    f.set_media(vec![media_row(5, None)]);
    let mut s = setup(cx, f);
    s.cx.dispatch_action(RunCommand::new("transport.record"));
    s.cx.run_until_parked();
    s
}

/// Mono rows of `columns` columns, every one −0.5…0.5.
fn take_rows(columns: u32) -> OverviewRows {
    OverviewRows {
        state: OverviewStateRow::Ready,
        channels: 1,
        columns,
        min: vec![-0.5; columns as usize],
        max: vec![0.5; columns as usize],
    }
}

impl Setup {
    /// `frames` of the take written, then one fast poll (33 ms).
    fn written(&mut self, frames: u64) {
        self.fake.with_pass(|r| r.frames = frames);
        self.cx.executor().advance_clock(Duration::from_millis(40));
        self.cx.run_until_parked();
    }

    /// The waveforms the next frame draws (the seam kept for it).
    fn drawn_waves(&mut self) -> Vec<DrawnWave> {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().keep_drawn_waves())
            .unwrap();
        self.redraw(1);
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().drawn_waves())
            .unwrap()
    }
}

/// The tree shows `Recording take` on the armed track, growing with what
/// is written, poll by poll; it is gone after Stop. The pass never
/// locates.
#[gpui::test]
fn the_recording_take_grows_on_its_track_and_goes_at_stop(cx: &mut TestAppContext) {
    let mut s = armed_vox(cx);
    assert!(s.find("image", RECORDING_TAKE).is_none(), "nothing written");
    s.fake.set_recording_waveform(take_rows(40));
    // 0.5 s: 15 360 ticks, 40 points at the default zoom.
    s.written(24_000);
    let canvas = s.canvas().bounds;
    let take = s.element("image", RECORDING_TAKE);
    assert_eq!(take.bounds.origin.x, canvas.origin.x);
    assert_eq!(
        take.bounds.origin.y,
        canvas.origin.y + px(RULER + 96. + 3.),
        "on Vox's row"
    );
    assert_eq!(take.bounds.size.width, px(40.));
    s.written(48_000);
    assert_eq!(
        s.element("image", RECORDING_TAKE).bounds.size.width,
        px(80.)
    );
    s.cx.dispatch_action(RunCommand::new("transport.record"));
    s.cx.run_until_parked();
    assert!(s.find("image", RECORDING_TAKE).is_none(), "gone after Stop");
    assert!(s.locates().is_empty(), "{:?}", s.fake.calls());
    assert!(!s.fake.calls().iter().any(|c| c.starts_with("locate")));
}

/// Render reads nothing: the poll reads each piece once, frames read
/// none.
#[gpui::test]
fn the_take_is_read_per_poll_not_per_frame(cx: &mut TestAppContext) {
    let mut s = armed_vox(cx);
    s.written(48_000);
    let reads = s.fake.reads("recording_waveform");
    assert_eq!(reads, 2, "two 40-point pieces, read in the poll");
    s.redraw(3);
    assert_eq!(s.fake.reads("recording_waveform"), reads);
}

/// At Stop the take turns into the same waveform: the bars drawn for the
/// take's last poll are the placed region's after Stop, and the region
/// reads `ready`.
#[gpui::test]
fn at_stop_the_take_becomes_the_same_waveform(cx: &mut TestAppContext) {
    let mut s = armed_vox(cx);
    // 0.75 s: 23 040 ticks, 60 points, one piece.
    s.fake.set_recording_waveform(take_rows(60));
    s.written(36_000);
    let take: Vec<DrawnWave> = s
        .drawn_waves()
        .into_iter()
        .filter(|w| w.kind == "take")
        .collect();
    assert_eq!(take.len(), 1, "{take:?}");
    // Stop places the region the take was.
    let mut region = audio_region(KICK, 0, 23_040, 5);
    region.frames = 36_000;
    s.fake
        .set_blocks(3, VOX, vec![events_block(0, 23_040, &[KICK])]);
    s.fake.set_events(3, VOX, vec![region]);
    s.fake.set_region_waveform(
        KICK,
        ScriptedWave {
            state: OverviewStateRow::Ready,
            channels: 1,
            min: -0.5,
            max: 0.5,
        },
    );
    s.cx.dispatch_action(RunCommand::new("transport.record"));
    s.cx.run_until_parked();
    s.redraw(1);
    let label = "Region kick.wav on Vox, bar 1, gain 0.0 dB";
    assert_eq!(s.value("button", label).as_deref(), Some("ready"));
    let after = s.drawn_waves();
    assert!(after.iter().all(|w| w.kind == "region"), "{after:?}");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].wave, take[0].wave, "the same wave rect");
    assert_eq!(
        waveform_bars(&after[0].rows, after[0].wave),
        waveform_bars(&take[0].rows, take[0].wave),
        "no visual jump"
    );
}

/// The painter joins side-by-side equal bars (one path, fewer
/// rectangles): what is covered is the same.
#[test]
fn equal_bars_side_by_side_join() {
    use vizdaw_gpui::region_drawing::merge_runs;
    let bars = waveform_bars(
        &rows(1, &[-0.5, -0.5, -0.5, 0.], &[0.5, 0.5, 0.5, 1.]),
        r(0., 0., 40., 20.),
    );
    assert_eq!(
        merge_runs(bars),
        vec![r(0., 5., 30., 10.), r(30., 0., 10., 10.)]
    );
}

/// Fix round 1 I1(e): normal frames keep no test bookkeeping.
#[gpui::test]
fn frames_keep_no_drawn_waves_unless_asked(cx: &mut TestAppContext) {
    let mut s = armed_vox(cx);
    s.fake.set_recording_waveform(take_rows(40));
    s.written(24_000);
    assert!(s.find("image", RECORDING_TAKE).is_some());
    let kept = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().drawn_waves())
        .unwrap();
    assert!(kept.is_empty(), "{kept:?}");
}

/// Fix round 1 M3: the region's first frame after Stop, before its own
/// read lands (a new file answers `Pending`), draws the take's last rows
/// in its place: the same bars just before and after Stop.
#[gpui::test]
fn the_regions_first_frame_after_stop_draws_the_takes_bars(cx: &mut TestAppContext) {
    let mut s = armed_vox(cx);
    s.fake.set_recording_waveform(take_rows(60));
    s.written(36_000);
    let take: Vec<DrawnWave> = s
        .drawn_waves()
        .into_iter()
        .filter(|w| w.kind == "take")
        .collect();
    assert_eq!(take.len(), 1, "{take:?}");
    let mut region = audio_region(KICK, 0, 23_040, 5);
    region.frames = 36_000;
    s.fake
        .set_blocks(3, VOX, vec![events_block(0, 23_040, &[KICK])]);
    s.fake.set_events(3, VOX, vec![region]);
    // No scripted overview: the core answers `Pending` for the new file.
    s.cx.dispatch_action(RunCommand::new("transport.record"));
    s.cx.run_until_parked();
    let label = "Region kick.wav on Vox, bar 1, gain 0.0 dB";
    assert_eq!(s.value("button", label).as_deref(), Some("pending"));
    let after = s.drawn_waves();
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].kind, "region");
    assert_eq!(after[0].wave, take[0].wave);
    assert_eq!(
        waveform_bars(&after[0].rows, after[0].wave),
        waveform_bars(&take[0].rows, take[0].wave),
        "the take's bars until the region's own land"
    );
}

/// Fix round 1 M1: bars narrower than half a point overlap; the one path
/// fills their union (non-zero), never holes where two overlap.
#[test]
fn overlapping_bars_fill_as_their_union() {
    use gpui::{FillRule, PathStyle, point, px};
    use vizdaw_gpui::region_drawing::waveform_path;
    let rows = rows(1, &[-0.5, -0.2, -0.5, -0.1], &[0.5, 0.2, 0.5, 0.9]);
    let wave = r(0., 0., 1., 20.);
    let bars = waveform_bars(&rows, wave);
    assert!(bars[0].max_x() > bars[1].x, "they overlap: {bars:?}");
    let path = waveform_path(&rows, wave, point(px(0.), px(0.))).expect("a path");
    assert!(
        matches!(&path.style, PathStyle::Fill(o) if o.fill_rule == FillRule::NonZero),
        "non-zero fill"
    );
}

/// A zoom asks for the waveforms at the new zoom at once, not at the
/// next frame: a window that draws no frames (hidden, a background app,
/// a locked screen) holds them by the first frame it draws. (Asked only
/// from a frame, the first frame after a zoom was always blank there,
/// and a capture right after the zoom showed a blank region.) The frame
/// that follows asks nothing more.
#[gpui::test]
fn a_zoom_asks_before_the_next_frame(cx: &mut TestAppContext) {
    let f = with_region(None);
    f.set_region_waveform(
        KICK,
        ScriptedWave {
            state: OverviewStateRow::Ready,
            channels: 1,
            min: -0.5,
            max: 0.5,
        },
    );
    let mut s = setup(cx, f);
    assert_eq!(s.value("button", KICK_LABEL).as_deref(), Some("ready"));
    for (factor, button) in [
        (1. / ZOOM_STEP, vizdaw_gpui::arrangement::ZOOM_IN),
        (ZOOM_STEP, vizdaw_gpui::arrangement::ZOOM_OUT),
    ] {
        let asked = s.fake.count("region_waveform");
        let reading = s
            .window
            .update(&mut s.cx, |v, _, cx| {
                v.zoom_by(factor, cx);
                // No frame has drawn the new zoom yet.
                v.app().read(cx).store.reading()
            })
            .unwrap();
        assert!(reading, "{button}: asked before the next frame");
        s.cx.run_until_parked();
        s.redraw(2);
        assert_eq!(
            s.fake.count("region_waveform"),
            asked + 1,
            "{button}: once, by the zoom: {:?}",
            s.fake.region_waveform_asks()
        );
        assert_eq!(s.value("button", KICK_LABEL).as_deref(), Some("ready"));
        assert_eq!(s.drawn_waves().len(), 1, "{button}: drawn");
    }
}

fn menu_items(s: &mut Setup) -> Vec<String> {
    s.elements()
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .map(|e| e.label)
        .collect()
}

fn reference_edits(s: &Setup) -> Vec<ReferenceEdit> {
    s.fake
        .edits()
        .into_iter()
        .filter_map(|e| match e {
            EditCommand::Reference { edit } => Some(edit),
            _ => None,
        })
        .collect()
}

/// `E/ArrangementView.swift:573-591`.
#[gpui::test]
fn a_reference_blocks_menu_offers_swifts_items(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click(ON_GROOVE);
    let items = menu_items(&mut s);
    assert_eq!(
        items,
        [
            OPEN_SEQUENCE,
            PARAMETERS,
            MAKE_PRIVATE_COPY,
            FLATTEN,
            RE_POINT_TO,
            "Bounce in Place",
            "Takes",
            "Delete"
        ]
    );
    s.click("menuitem", RE_POINT_TO);
    let items = menu_items(&mut s);
    assert_eq!(&items[items.len() - 2..], ["Beat", "Song"], "not Groove");
}

#[gpui::test]
fn a_reference_is_bounced_from_its_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click(ON_GROOVE);
    s.click("menuitem", "Bounce in Place");
    let jobs = s.fake.jobs_started();
    let asked: Vec<_> = jobs.iter().map(|j| &j.request).collect();
    let want = vizdaw_ffi::InPlaceRequestRow {
        seq: 3,
        lanes: vec![],
        regions: vec![7],
    };
    assert_eq!(asked, [&JobRequest::BounceInPlace(want)]);
}

#[gpui::test]
fn an_events_blocks_menu_offers_make_reference(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click(ON_CHORDS);
    let items = menu_items(&mut s);
    assert_eq!(
        items,
        [
            "Open in Piano Roll",
            "Open in List",
            MAKE_REFERENCE,
            "Takes",
            "Delete"
        ]
    );
    s.click("menuitem", MAKE_REFERENCE);
    assert_eq!(
        reference_edits(&s),
        [ReferenceEdit::FromSelection {
            seq: 3,
            per_lane: false,
            round_to_bars: true,
            loop_count: 1
        }]
    );
    let range = s.model(|d| d.selection().time_range);
    assert_eq!(range, Some(TickRange { start: 0, end: BAR }));
}

#[gpui::test]
fn the_reference_items_send_their_edits(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click(ON_GROOVE);
    s.click("menuitem", MAKE_PRIVATE_COPY);
    s.right_click(ON_GROOVE);
    s.click("menuitem", FLATTEN);
    s.right_click(ON_GROOVE);
    s.click("menuitem", RE_POINT_TO);
    s.click("menuitem", "Beat");
    assert_eq!(
        reference_edits(&s),
        [
            ReferenceEdit::MakePrivateCopy { event: 7 },
            ReferenceEdit::Flatten { event: 7 },
            ReferenceEdit::RePoint {
                event: 7,
                target: 1
            },
        ]
    );
}

#[gpui::test]
fn parameters_starts_the_draft(cx: &mut TestAppContext) {
    let f = editor_fake();
    f.set_events(
        3,
        30,
        vec![EventRow {
            kind: EventKindRow::Reference,
            ref_seq: Some(2),
            duration: 4 * BAR,
            ..EventRow::blank(7, 0, EventKindRow::Reference)
        }],
    );
    let mut s = setup(cx, f);
    s.right_click(ON_GROOVE);
    s.click("menuitem", PARAMETERS);
    assert_eq!(s.model(|d| d.reference_draft().map(|r| r.event)), Some(7));
}

#[gpui::test]
fn a_double_click_on_a_reference_opens_its_sequence(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.double_click(ON_GROOVE);
    assert_eq!(s.model(|d| d.selected_seq()), Some(2));
    assert_eq!(s.model(|d| d.navigation().to_vec()), [3]);
    assert!(s.model(|d| d.layout().detail.is_none()));
}

#[gpui::test]
fn the_back_button_names_the_parent_and_hides_with_the_trail(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    assert!(s.find("button", "◀ Song").is_none());
    s.double_click(ON_GROOVE);
    let back = s.element("button", "◀ Song");
    assert!(back.enabled);
    s.click("button", "◀ Song");
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
    assert!(s.find("button", "◀ Song").is_none());
}

#[gpui::test]
fn secondary_left_bracket_goes_back(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.double_click(ON_GROOVE);
    s.keys("secondary-[");
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
    assert!(s.model(|d| d.navigation().is_empty()));
}

/// Two documents: Flatten from A's block menu reaches A's session only
/// (slice 10e Outcome 5).
#[gpui::test]
fn a_block_menu_acts_on_its_own_window(cx: &mut TestAppContext) {
    let (a, b) = (Arc::new(editor_fake()), Arc::new(editor_fake()));
    let queue = std::sync::Mutex::new(std::collections::VecDeque::from([a.clone(), b.clone()]));
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || {
            let f = queue.lock().unwrap().pop_front().expect("a fake left");
            Ok(f as Arc<dyn vizdaw_app::session::DocSession>)
        }),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    let app = cx.update(|cx| vizdaw_gpui::install(store, cx));
    let mut wins = vec![];
    for fake in [a.clone(), b.clone()] {
        let window = cx.update(|cx| vizdaw_gpui::new_demo(cx).expect("a demo window"));
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        fake.clear_calls();
        wins.push((window, vcx));
    }
    let (window, vcx) = wins.remove(0);
    let mut s = Setup {
        fake: a.clone(),
        app,
        window,
        cx: vcx,
    };
    s.cx.update(|window, _| window.activate_window());
    s.right_click(ON_GROOVE);
    s.click("menuitem", FLATTEN);
    assert_eq!(reference_edits(&s), [ReferenceEdit::Flatten { event: 7 }]);
    assert!(
        b.edits()
            .iter()
            .all(|e| !matches!(e, EditCommand::Reference { .. }))
    );
}

fn reference_fake(loops: i64) -> FakeSession {
    let f = editor_fake();
    f.set_events(
        3,
        30,
        vec![EventRow {
            kind: EventKindRow::Reference,
            ref_seq: Some(2),
            duration: 4 * BAR,
            ref_loops: loops as u32,
            ..EventRow::blank(7, 0, EventKindRow::Reference)
        }],
    );
    f
}

fn open_parameters(s: &mut Setup) {
    s.right_click(ON_GROOVE);
    s.click("menuitem", PARAMETERS);
}

fn sheet_label(s: &mut Setup) -> Option<String> {
    s.window.read_with(&s.cx, |v, _| v.sheet_label()).unwrap()
}

#[gpui::test]
fn parameters_opens_the_reference_sheet_on_its_draft(cx: &mut TestAppContext) {
    let mut s = setup(cx, reference_fake(2));
    open_parameters(&mut s);
    assert_eq!(
        sheet_label(&mut s).as_deref(),
        Some(vizdaw_gpui::sheets::reference::LABEL)
    );
    assert!(s.find("text", "Repeats: 2").is_some());
    s.click("button", "Increase Transpose");
    s.click("button", "Increase Transpose");
    assert!(s.find("text", "Transpose: 2 semitones").is_some());
    s.fake.clear_calls();
    s.click("button", "Apply");
    assert_eq!(
        reference_edits(&s),
        [ReferenceEdit::SetParams {
            event: 7,
            length: None,
            loop_count: 2,
            transpose: 2
        }]
    );
    assert_eq!(sheet_label(&mut s), None);
}

#[gpui::test]
fn cancel_sends_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, reference_fake(2));
    open_parameters(&mut s);
    s.fake.clear_calls();
    s.click("button", "Increase Transpose");
    s.click("button", "Cancel");
    assert!(reference_edits(&s).is_empty());
    assert_eq!(sheet_label(&mut s), None);
    assert!(s.model(|d| d.reference_draft().is_none()));
}

#[gpui::test]
fn the_steppers_follow_their_toggles(cx: &mut TestAppContext) {
    let mut s = setup(cx, reference_fake(2));
    open_parameters(&mut s);
    let len = "Increase Length";
    assert!(!s.element("button", len).enabled);
    s.click("checkbox", "Use the sequence's length");
    assert!(s.element("button", len).enabled);
    assert!(s.element("button", "Increase Repeats").enabled);
    s.click("checkbox", "Fill the length with repeats");
    assert!(!s.element("button", "Increase Repeats").enabled);
}

#[gpui::test]
fn parameters_on_a_missing_row_does_not_reuse_a_stale_draft(cx: &mut TestAppContext) {
    // The block lists event 7, but the lane read holds only an older
    // reference (event 8): Parameters... finds no row for the block.
    let f = reference_fake(2);
    f.set_events(
        3,
        30,
        vec![EventRow {
            kind: EventKindRow::Reference,
            ref_seq: Some(2),
            duration: 4 * BAR,
            ref_loops: 2,
            ..EventRow::blank(8, 0, EventKindRow::Reference)
        }],
    );
    let mut s = setup(cx, f);
    // A draft left behind for reference 8 (its sheet was taken down by hand).
    let mut old = reference_block(0, 4 * BAR, "Old");
    old.events = vec![8];
    s.model_mut(|d| d.edit_reference(30, &old));
    assert_eq!(s.model(|d| d.reference_draft().map(|r| r.event)), Some(8));
    s.fake.clear_calls();
    open_parameters(&mut s);
    assert_eq!(sheet_label(&mut s), None);
    assert!(s.model(|d| d.reference_draft().is_none()));
    assert!(reference_edits(&s).is_empty());
}

struct NoCalls;

impl vizdaw_gpui::control::CallSource for NoCalls {
    fn next_call(&self) -> Option<core_control::server::Call> {
        None
    }
    fn reply(&self, _: u64, _: Result<serde_json::Value, core_control::ControlError>) -> bool {
        true
    }
}

#[gpui::test]
fn under_the_channel_parameters_opens_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, reference_fake(2));
    s.cx.update(|_, cx| control::pump(&NoCalls, cx));
    open_parameters(&mut s);
    assert_eq!(sheet_label(&mut s), None);
    assert_eq!(
        s.status().as_deref(),
        Some(vizdaw_gpui::sheets::reference::ON_CHANNEL)
    );
    assert!(s.model(|d| d.reference_draft().is_none()));
}

#[gpui::test]
fn no_sequence_offers_new_sequence(cx: &mut TestAppContext) {
    let mut s = setup(cx, FakeSession::new(vec![]));
    assert!(
        s.find("text", "No Sequence").is_some(),
        "{:#?}",
        s.elements()
    );
    assert!(
        s.find("text", "Add a sequence to arrange tracks in.")
            .is_some()
    );
    let at = s.element("button", "New Sequence").bounds.center();
    s.cx.simulate_click(at, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(
        s.fake.templates(),
        [("Sequence 1".to_owned(), vizdaw_ffi::SequenceTemplate::Empty)]
    );
}

/// A block dragged through the channel lands as a mouse drag does; the
/// reply counts a press, the moves and a release.
#[gpui::test]
fn a_channel_drag_moves_a_block(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.fake.clear_calls();
    let (from, to) = (s.pt(ON_CHORDS), s.pt((ON_CHORDS.0 + 160., ON_CHORDS.1)));
    let xy = |p: Point<Pixels>| json!({"x": f32::from(p.x), "y": f32::from(p.y)});
    let r = s.channel_ok(
        "ui.drag",
        json!({"from": xy(from), "to": xy(to), "steps": 4}),
    );
    assert_eq!(r["events"], 6);
    assert_eq!(r["x"].as_f64(), Some(f64::from(f32::from(to.x))));
    assert_eq!(r["y"].as_f64(), Some(f64::from(f32::from(to.y))));
    assert_eq!(
        s.drag_calls().first().map(String::as_str),
        Some("begin_edit(Move Block)")
    );
    assert_eq!(s.drag_calls().last().map(String::as_str), Some("end_edit"));
    assert_eq!(s.fake.gesture_edits().last(), Some(&mv(&[1, 2], BAR, None)));
    assert!(!s.model(|d| d.gesture_open()), "released");
}

#[gpui::test]
fn the_ruler_snaps_its_range_and_its_click(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(45., 10.), s.at(195., 10.));
    s.drag(from, to);
    s.release(to);
    assert_eq!(
        s.time_range(),
        Some(TickRange {
            start: BAR / 4,
            end: 5 * BAR / 4
        })
    );
    let at = s.at(165., 10.);
    s.click_at(at);
    assert_eq!(s.locates().last(), Some(&format!("locate({BAR})")));
    s.model_mut(|d| d.update_layout(|l| l.snap.enabled = false));
    s.click_at(at);
    assert_eq!(s.locates().last(), Some(&format!("locate({})", 165 * 384)));
}

#[gpui::test]
fn follow_off_leaves_the_view(cx: &mut TestAppContext) {
    let fake = with_blocks();
    fake.set_transport(|t| {
        t.seq = Some(3);
        t.playing = false;
        t.tick = 400 * BAR;
        t.ticks_per_second = 0.;
    });
    let mut s = setup(cx, fake);
    assert_eq!(s.value("button", "Follow").as_deref(), Some("on"));
    s.click("button", "Follow");
    assert_eq!(s.value("button", "Follow").as_deref(), Some("off"));
    assert!(!s.model(|d| d.layout().follow));
    s.fake.set_transport(|t| t.playing = true);
    s.cx.executor().advance_clock(Duration::from_millis(300));
    s.cx.run_until_parked();
    let origin = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.arrangement().axis().origin())
            .unwrap()
    };
    let doc = s.doc();
    let playing = s.app.read_with(&s.cx, |a, _| {
        a.transport(doc).is_some_and(|t| t.state().playing)
    });
    assert!(playing, "the transport is playing and read");
    assert_eq!(origin(&mut s), 0, "the view stays put");
    s.click("button", "Follow");
    assert_eq!(s.value("button", "Follow").as_deref(), Some("on"));
    s.cx.executor().advance_clock(Duration::from_millis(300));
    s.cx.run_until_parked();
    assert_eq!(origin(&mut s), 400 * BAR - 16 * 384);
}

// ---------------------------------------------------------------------
// Region handles (Swift `RegionHandleViewTests`; plan 10q Task 5)

/// The top of region 7 (Vox, row 2) in canvas points: x 0-160, y 121-163,
/// 600 frames a point.
const TOP: f32 = 121.;
/// On its gain band, clear of the corners.
const BAND_AT: (f32, f32) = (80., TOP + 1.);

fn crossfaded() -> FakeSession {
    let f = with_region(None);
    let mut r = audio_region(KICK, 0, BAR, 5);
    r.fade_in.length = 12_000;
    r.crossfade = true;
    r.overlap_with = Some(9);
    r.overlap_frames = 30_000;
    f.set_events(3, VOX, vec![r]);
    f
}

fn set_gain(event: u64, gain_db: f32) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::SetGain { event, gain_db },
    }
}

impl Setup {
    fn readout(&mut self) -> Option<(String, vizdaw_app::arrangement::Point)> {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().readout())
            .unwrap()
    }

    /// A gain drag in progress, 20 points up.
    fn drag_gain(&mut self) {
        self.press_and_move(BAND_AT, (80., TOP - 19.), Modifiers::none());
        assert_eq!(
            self.model(|d| d.gesture().map(|g| g.label.clone()))
                .as_deref(),
            Some("Region Gain")
        );
    }

    /// The open gesture goes and another view opens its own.
    fn replace_gesture(&mut self) {
        self.model_mut(|d| {
            assert!(d.cancel_gesture());
            assert!(d.begin_gesture("Other", vec![(3, 31)]));
        });
    }

    fn other_is_open(&mut self) -> bool {
        self.model(|d| {
            d.gesture()
                .is_some_and(|g| g.label == "Other" && !g.finishing && g.applied.is_none())
        })
    }
}

#[gpui::test]
fn a_corner_drag_is_one_fade_in_step(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.fake.clear_calls();
    s.press_and_move((1., TOP + 2.), (41., TOP + 2.), Modifiers::none());
    assert_eq!(s.readout(), None, "a fade has none");
    s.release_with((41., TOP + 2.), Modifiers::none());
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Fade In)");
    assert_eq!(s.drag_calls().last().unwrap(), "end_edit");
    let Some(EditCommand::Audio {
        edit:
            AudioEdit::SetFades {
                event,
                fade_in,
                fade_out,
            },
    }) = s.fake.gesture_edits().last().cloned()
    else {
        panic!("{:?}", s.fake.gesture_edits())
    };
    assert_eq!((event, fade_in.length, fade_out.length), (KICK, 24_000, 0));
    assert!(!s.model(|d| d.gesture_open()));
}

#[gpui::test]
fn a_top_edge_drag_changes_the_gain(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.fake.clear_calls();
    s.press_and_move(BAND_AT, (80., TOP - 19.), Modifiers::none());
    let (text, at) = s.readout().expect("a readout");
    assert_eq!(text, "+5.0 dB");
    // By the pointer, in body points.
    assert_eq!((at.x, at.y), (92., TOP - 19. - RULER - 20.));
    s.release_with((80., TOP - 19.), Modifiers::none());
    assert_eq!(s.readout(), None);
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Region Gain)");
    assert_eq!(s.drag_calls().last().unwrap(), "end_edit");
    assert_eq!(s.fake.gesture_edits().last(), Some(&set_gain(KICK, 5.)));
}

#[gpui::test]
fn light_mode_ignores_the_handles(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.model_mut(|d| d.update_layout(|l| l.light_mode = LightMode::On));
    s.fake.clear_calls();
    s.press_and_move(BAND_AT, (240., TOP + 1.), Modifiers::none());
    s.release_with((240., TOP + 1.), Modifiers::none());
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Move Region)");
}

#[gpui::test]
fn the_body_still_moves_the_block(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.fake.clear_calls();
    s.press_and_move((80., TOP + 24.), (300., TOP + 24.), Modifiers::none());
    s.release_with((300., TOP + 24.), Modifiers::none());
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Move Region)");
    assert_eq!(s.drag_calls().last().unwrap(), "end_edit");
    assert!(!s.model(|d| d.gesture_open()));
}

#[gpui::test]
fn an_option_click_on_the_top_edge_resets_the_gain(cx: &mut TestAppContext) {
    let fake = with_region(None);
    let mut row = audio_region(KICK, 0, BAR, 5);
    row.gain_db = 3.;
    fake.set_events(3, VOX, vec![row]);
    let mut s = setup(cx, fake);
    s.click_with(BAND_AT, alt());
    assert_eq!(s.fake.edits().last(), Some(&set_gain(KICK, 0.)));
    assert!(s.selection().events.is_empty(), "the click only resets");
}

#[gpui::test]
fn a_double_click_on_a_handle_opens_the_block(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.fake.clear_calls();
    s.double_click((1., TOP + 2.));
    assert_eq!(
        s.model(|d| d.layout().detail.as_ref().map(|d| d.target)),
        Some(EditorTarget::Block {
            seq: 3,
            lane: VOX,
            start: 0,
            end: BAR
        })
    );
    assert!(
        !s.drag_calls().iter().any(|c| c.starts_with("begin_edit")),
        "no fade gesture"
    );
}

#[gpui::test]
fn a_handle_click_selects_the_region_and_shift_adds(cx: &mut TestAppContext) {
    // The block holds another event: a click on it would select both.
    let fake = with_region(None);
    fake.set_blocks(3, VOX, vec![events_block(0, BAR, &[KICK, 8])]);
    let mut s = setup(cx, fake);
    s.model_mut(|d| {
        d.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![GROOVE_LANE],
            events: vec![99],
        })
    });
    assert_eq!(s.selection().events, [99]);
    s.click_with(BAND_AT, Modifiers::shift());
    assert_eq!(s.selection().events, [99, KICK]);
    assert_eq!(s.selected_lanes(), [30, VOX]);
    s.click_with(BAND_AT, Modifiers::none());
    assert_eq!(s.selection().events, [KICK], "a plain click replaces it");
    assert_eq!(s.selected_lanes(), [VOX]);
}

#[gpui::test]
fn the_x_drag_is_one_crossfade_step(cx: &mut TestAppContext) {
    let mut s = setup(cx, crossfaded());
    s.fake.clear_calls();
    s.press_and_move((20., TOP + 2.), (30., TOP + 2.), Modifiers::none());
    let to = s.pt((40., TOP + 2.));
    s.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.readout().expect("a readout").0, "500 ms");
    s.release_with((40., TOP + 2.), Modifiers::none());
    assert_eq!(s.readout(), None);
    let calls = s.drag_calls();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert_eq!(calls[0], "begin_edit(Crossfade)");
    assert_eq!(calls[3], "end_edit");
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Audio {
            edit: AudioEdit::Crossfade {
                event: KICK,
                length: CrossfadeLengthRow::Frames { frames: 24_000 },
                shape: FadeShapeRow::Linear,
            }
        })
    );
    assert!(s.fake.edits().is_empty(), "no edit outside the gesture");
    assert!(!s.model(|d| d.gesture_open()));
}

#[gpui::test]
fn escape_during_the_x_drag_edits_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, crossfaded());
    s.fake.clear_calls();
    s.press_and_move((20., TOP + 2.), (40., TOP + 2.), Modifiers::none());
    s.keys("escape");
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Crossfade)");
    assert_eq!(s.drag_calls().last().unwrap(), "abort_edit");
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.readout(), None);
    assert!(s.fake.edits().is_empty());
    // The release after Escape sends nothing.
    let before = s.drag_calls();
    s.release_with((40., TOP + 2.), Modifiers::none());
    assert_eq!(s.drag_calls(), before);
    assert!(!before.iter().any(|c| c == "end_edit"));
    assert!(s.selection().events.is_empty(), "nor is it a click");
}

#[gpui::test]
fn a_refused_x_drag_end_says_why(cx: &mut TestAppContext) {
    let why = "The crossfade cannot be longer than the overlap.";
    let mut s = setup(cx, crossfaded());
    s.fake.clear_calls();
    s.press_and_move((20., TOP + 2.), (40., TOP + 2.), Modifiers::none());
    s.fake.fail_next(
        "edit_gesture",
        vizdaw_ffi::VizError::Model {
            message: why.into(),
        },
    );
    s.release_with((60., TOP + 2.), Modifiers::none());
    assert_eq!(s.status().as_deref(), Some(why));
    assert_eq!(s.drag_calls().last().unwrap(), "abort_edit");
    assert!(!s.drag_calls().iter().any(|c| c == "end_edit"));
    assert!(!s.model(|d| d.gesture_open()));
}

#[gpui::test]
fn focus_loss_cancels_a_handle_drag(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.fake.clear_calls();
    s.drag_gain();
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.drag_calls().last().unwrap(), "abort_edit");
    assert_eq!(s.readout(), None);
    let before = s.drag_calls();
    s.release_with((80., TOP - 19.), Modifiers::none());
    assert_eq!(s.drag_calls(), before, "its release does nothing");
    // The next press starts afresh.
    s.fake.clear_calls();
    s.drag_gain();
    s.release_with((80., TOP - 19.), Modifiers::none());
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Region Gain)");
    assert_eq!(s.drag_calls().last().unwrap(), "end_edit");
}

#[gpui::test]
fn the_pencil_has_no_handles(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.click("button", "Pencil");
    s.fake.clear_calls();
    s.press_and_move(BAND_AT, (80., TOP - 19.), Modifiers::none());
    s.release_with((80., TOP - 19.), Modifiers::none());
    assert!(s.drag_calls().is_empty(), "{:?}", s.drag_calls());
    s.click("button", "Arrow");
    s.drag_gain();
}

/// Escape, focus loss, the Mix view and a press after a lost release each
/// end a handle drag whose own gesture is gone, and leave the gesture
/// another view has open since.
#[gpui::test]
fn cancelling_a_handle_drag_leaves_another_views_gesture(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    for way in ["escape", "focus", "mix", "press"] {
        s.drag_gain();
        s.replace_gesture();
        s.fake.clear_calls();
        match way {
            "escape" => s.keys("escape"),
            "focus" => {
                s.cx.deactivate_window();
                s.cx.run_until_parked();
                s.window
                    .update(&mut s.cx, |_, window, _| window.activate_window())
                    .unwrap();
                s.cx.run_until_parked();
            }
            "mix" => {
                s.channel_ok("command.run", json!({"id": "ui.view_mix"}));
            }
            _ => {
                let at = s.pt(BAND_AT);
                s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
                s.cx.run_until_parked();
            }
        }
        assert!(s.other_is_open(), "{way}");
        assert_eq!(s.readout(), None, "{way}");
        assert!(s.drag_calls().is_empty(), "{way}: {:?}", s.drag_calls());
        if way == "mix" {
            s.channel_ok("command.run", json!({"id": "ui.view_arrange"}));
        }
        s.release_with((80., TOP - 19.), Modifiers::none());
        assert!(s.other_is_open(), "{way}, released");
        s.model_mut(|d| {
            d.cancel_gesture();
        });
    }
}

/// A handle press that could open no gesture (another view's is open)
/// has none to cancel.
#[gpui::test]
fn escape_after_a_refused_handle_begin_leaves_the_open_gesture(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    for dragged in [false, true] {
        s.model_mut(|d| assert!(d.begin_gesture("Other", vec![(3, 31)])));
        s.fake.clear_calls();
        let to = if dragged { (80., TOP - 19.) } else { BAND_AT };
        s.press_and_move(BAND_AT, to, Modifiers::none());
        s.keys("escape");
        assert!(s.other_is_open(), "dragged: {dragged}");
        s.release_with(to, Modifiers::none());
        assert!(s.other_is_open(), "dragged: {dragged}");
        assert!(s.drag_calls().is_empty(), "{:?}", s.drag_calls());
        s.model_mut(|d| {
            d.cancel_gesture();
        });
    }
}

/// Escape on a block drag cancels only the drag's own gesture: another
/// view's stays open, and the release changes nothing.
#[gpui::test]
fn escape_on_a_block_drag_leaves_another_gesture(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.press_and_move((80., TOP + 24.), (300., TOP + 24.), Modifiers::none());
    s.replace_gesture();
    s.fake.clear_calls();
    s.keys("escape");
    assert!(s.other_is_open());
    s.release_with((300., TOP + 24.), Modifiers::none());
    assert!(s.other_is_open(), "released");
    assert!(s.drag_calls().is_empty(), "{:?}", s.drag_calls());
    assert_eq!(s.undo_label(), None);
}

/// A gesture the canvas did not open, its End waiting on Busy, survives
/// Escape on the focused canvas, also after a drag of the canvas's own.
#[gpui::test]
fn escape_in_the_arrangement_leaves_another_views_pending_end(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.press_and_move(ON_CHORDS, (300., ON_CHORDS.1), Modifiers::none());
    s.release_with((300., ON_CHORDS.1), Modifiers::none());
    assert!(!s.model(|d| d.gesture_open()));
    assert!(s.canvas_focused());
    s.fake.fail_next("end_edit", busy());
    s.model_mut(|d| {
        assert!(d.begin_gesture("Other", vec![(3, 31)]));
        d.end_gesture(None);
    });
    assert!(s.model(|d| d.gesture().is_some_and(|g| g.finishing)));
    s.fake.clear_calls();
    s.keys("escape");
    assert!(
        s.model(|d| d
            .gesture()
            .is_some_and(|g| g.label == "Other" && g.finishing)),
        "the other view's End still waits"
    );
    assert!(s.drag_calls().is_empty(), "{:?}", s.drag_calls());
    s.model_mut(|d| d.tick());
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.drag_calls().last().unwrap(), "end_edit");
}

/// A gain drag released with its `end_edit` meeting Busy.
fn release_gain_on_busy(s: &mut Setup) {
    s.drag_gain();
    s.fake.fail_next("end_edit", busy());
    s.release_with((80., TOP - 19.), Modifiers::none());
    assert!(s.model(|d| d.gesture().is_some_and(|g| g.finishing)));
    assert_eq!(s.readout(), None);
}

/// As a block drag's: the tick closes it as one undo step, and focus loss
/// leaves it to the tick.
#[gpui::test]
fn a_handle_end_pending_on_busy_is_retried(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.fake.clear_calls();
    release_gain_on_busy(&mut s);
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(!s.drag_calls().iter().any(|c| c == "abort_edit"));
    s.model_mut(|d| d.tick());
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.drag_calls().last().unwrap(), "end_edit");
    assert_eq!(s.undo_label().as_deref(), Some("Region Gain"));
}

/// Escape aborts a pending handle end, also once the handle is pressed
/// again; an abort that meets Busy itself is retried.
#[gpui::test]
fn escape_aborts_a_handle_end_pending_on_busy(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    for pressed in [false, true] {
        s.fake.clear_calls();
        release_gain_on_busy(&mut s);
        if pressed {
            s.press_and_move(BAND_AT, (80., TOP - 9.), Modifiers::none());
        }
        s.keys("escape");
        assert!(!s.model(|d| d.gesture_open()), "pressed: {pressed}");
        assert!(!s.fake.edit_is_open());
        assert_eq!(s.drag_calls().last().unwrap(), "abort_edit");
        assert!(!s.drag_calls().iter().any(|c| c == "end_edit"));
        if pressed {
            s.release_with((80., TOP - 9.), Modifiers::none());
        }
    }
    s.fake.clear_calls();
    release_gain_on_busy(&mut s);
    s.fake.fail_next("abort_edit", busy());
    s.keys("escape");
    s.model_mut(|d| d.tick());
    assert!(!s.model(|d| d.gesture_open()));
    assert!(!s.fake.edit_is_open());
    assert_eq!(s.undo_label(), None);
}

/// Auto-scroll runs for a handle drag too.
#[gpui::test]
fn a_handle_drag_near_the_edge_scrolls(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    let edge = (f32::from(s.canvas().bounds.size.width) - 4., TOP + 2.);
    s.press_and_move((1., TOP + 2.), edge, Modifiers::none());
    let first = s.fake.gesture_edits().last().cloned();
    s.cx.executor().advance_clock(Duration::from_millis(200));
    s.cx.run_until_parked();
    let origin = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().axis().origin())
        .unwrap();
    assert!(origin > 0, "the view scrolled");
    assert_eq!(s.fake.gesture_edits().last().cloned(), first);
    s.release_with(edge, Modifiers::none());
    assert!(!s.model(|d| d.gesture_open()));
}

/// Inside the gain band, under the outline's stroke
/// (`E/RegionDrawing.swift:44-47`).
#[test]
fn the_gain_line_sits_below_the_outline() {
    use vizdaw_gpui::region_drawing::gain_line_rect;
    assert_eq!(gain_line_rect(r(30., 2., 120., 40.)), r(31., 4., 118., 1.5));
    assert_eq!(gain_line_rect(r(0., 0., 1., 40.)).width, 0.);
}

// ---------------------------------------------------------------------
// The fade-shape menu (Swift `ArrangementView.menu(for:)`; plan 10q Task 7)

/// Region 7 with a 12 000-frame linear fade in: x 0-20 of its row.
fn faded() -> FakeSession {
    let f = with_region(None);
    let mut r = audio_region(KICK, 0, BAR, 5);
    r.fade_in.length = 12_000;
    f.set_events(3, VOX, vec![r]);
    f
}

impl Setup {
    /// The open menu's items: title and whether checked.
    fn menu_items(&mut self) -> Vec<(String, bool)> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| (e.label, e.selected))
            .collect()
    }
}

fn shapes(fade: &str, on: usize) -> Vec<(String, bool)> {
    ["Linear", "Equal Power", "Exponential", "S-Curve"]
        .iter()
        .enumerate()
        .map(|(i, s)| (format!("{fade}: {s}"), i == on))
        .collect()
}

#[gpui::test]
fn a_right_click_in_a_fade_opens_its_shapes(cx: &mut TestAppContext) {
    let mut s = setup(cx, faded());
    s.right_click((10., TOP + 20.));
    assert_eq!(s.menu_items(), shapes("Fade In", 0));
    s.fake.clear_calls();
    s.click("menuitem", "Fade In: S-Curve");
    assert!(s.menu_items().is_empty(), "it closes");
    let sets: Vec<_> = s
        .fake
        .edits()
        .into_iter()
        .filter(|c| {
            matches!(
                c,
                EditCommand::Audio {
                    edit: AudioEdit::SetFades { .. }
                }
            )
        })
        .collect();
    assert_eq!(sets.len(), 1);
    let EditCommand::Audio {
        edit: AudioEdit::SetFades { event, fade_in, .. },
    } = &sets[0]
    else {
        unreachable!()
    };
    assert_eq!(
        (*event, fade_in.length, fade_in.shape),
        (KICK, 12_000, FadeShapeRow::SCurve)
    );
    // Outside the fade, the block's menu.
    s.right_click((80., TOP + 20.));
    let titles: Vec<_> = s.menu_items().into_iter().map(|(t, _)| t).collect();
    assert!(titles.contains(&"Delete".to_string()), "{titles:?}");
    assert!(!titles.iter().any(|t| t.starts_with("Fade In")));
}

#[gpui::test]
fn light_mode_opens_the_block_menu_in_a_fade(cx: &mut TestAppContext) {
    let mut s = setup(cx, faded());
    s.model_mut(|d| d.update_layout(|l| l.light_mode = LightMode::On));
    s.right_click((10., TOP + 20.));
    let titles: Vec<_> = s.menu_items().into_iter().map(|(t, _)| t).collect();
    assert!(titles.contains(&"Delete".to_string()), "{titles:?}");
    assert!(!titles.iter().any(|t| t.starts_with("Fade In")));
}

#[gpui::test]
fn the_xs_menu_adds_remove_crossfade(cx: &mut TestAppContext) {
    let mut s = setup(cx, crossfaded());
    s.right_click((10., TOP + 20.));
    let mut expected = shapes("Crossfade", 0);
    expected.push(("Remove Crossfade".into(), false));
    assert_eq!(s.menu_items(), expected);
    s.click("menuitem", "Remove Crossfade");
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Audio {
            edit: AudioEdit::RemoveCrossfade { event: KICK }
        })
    );
    assert!(s.menu_items().is_empty());
}

/// A pick uses the region as it is when picked: a menu opened on a fade in
/// that is a crossfade by then edits nothing.
#[gpui::test]
fn a_pick_after_the_fade_changed_kind_edits_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, faded());
    s.right_click((10., TOP + 20.));
    let before = s.fake.edits().len();
    let mut r = audio_region(KICK, 0, BAR, 5);
    r.fade_in.length = 12_000;
    r.crossfade = true;
    s.fake.set_events(3, VOX, vec![r]);
    let mut snap = s.fake.snap();
    snap.version += 1;
    s.fake.set_idle(Some(snap));
    s.tick();
    s.click("menuitem", "Fade In: S-Curve");
    assert_eq!(s.fake.edits().len(), before);
    assert!(s.menu_items().is_empty(), "it closes anyway");
}

fn delete_of(events: &[u64]) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Delete {
            events: events.to_vec(),
        },
    }
}

/// Delete and Forward Delete, while the canvas has the keyboard, delete
/// the selected regions (the shown tracks' events) as one edit; nothing
/// selected does nothing; an event the arrangement does not show is left.
#[gpui::test]
fn delete_removes_the_selected_regions(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    // Nothing selected: nothing is sent and no undo step is made.
    s.click_with(EMPTY_CHORDS, Modifiers::none());
    assert!(s.selection().events.is_empty());
    s.fake.clear_calls();
    s.keys("backspace");
    s.keys("delete");
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    assert_eq!(s.undo_label(), None);

    // A clicked block, then Delete.
    s.click_with(ON_CHORDS, Modifiers::none());
    assert_eq!(s.selection().events, [1, 2]);
    s.keys("backspace");
    assert_eq!(s.fake.edits(), [delete_of(&[1, 2])]);

    // Forward Delete too; an event that is not in any block stays out.
    s.click_with(ON_CHORDS, Modifiers::none());
    s.model_mut(|d| {
        d.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![],
            events: vec![3, 77],
        })
    });
    s.keys("delete");
    assert_eq!(s.fake.edits().last(), Some(&delete_of(&[3])));
    assert_eq!(s.fake.edits().len(), 2);
}

/// During step entry, Delete over the arrangement is still Delete Last
/// Step (the roll's and the List's rule).
#[gpui::test]
fn delete_stays_delete_last_step_during_step_entry(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click_with(ON_CHORDS, Modifiers::none());
    assert_eq!(s.selection().events, [1, 2]);
    s.model_mut(|d| {
        d.start_step_entry().unwrap();
    });
    assert!(s.model(|d| d.step_entry_on()));
    s.fake.clear_calls();
    s.keys("backspace");
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    assert_eq!(s.fake.step_inputs().len(), 1);
}

/// Select All (⌘A) with the canvas holding the keyboard selects every
/// event of every track of the shown sequence; Delete then deletes them
/// all in one edit.
#[gpui::test]
fn select_all_selects_every_event_in_the_arrangement(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click_with(EMPTY_CHORDS, Modifiers::none());
    s.keys("secondary-a");
    let sel = s.selection();
    let mut events = sel.events.clone();
    events.sort_unstable();
    assert_eq!(events, [1, 2, 3, 9]);
    let mut lanes: Vec<u64> = sel.lanes.iter().map(|l| l.lane).collect();
    lanes.sort_unstable();
    assert_eq!(lanes, [30, 31]);
    s.fake.clear_calls();
    s.keys("backspace");
    let edits = s.fake.edits();
    let [
        EditCommand::Event {
            edit: EventEdit::Delete { events },
        },
    ] = edits.as_slice()
    else {
        panic!("{edits:?}");
    };
    let mut events = events.clone();
    events.sort_unstable();
    assert_eq!(events, [1, 2, 3, 9]);
}

/// A text field holding the keyboard keeps ⌘A for its text: the
/// document's selection is not touched.
#[gpui::test]
fn select_all_in_a_text_field_selects_its_text(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.click_with(ON_CHORDS, Modifiers::none());
    assert_eq!(s.selection().events, [1, 2]);
    let field = s
        .elements()
        .into_iter()
        .find(|e| e.label == "Position")
        .expect("the Position field");
    s.click_at(field.bounds.center());
    s.fake.clear_calls();
    s.keys("secondary-a");
    assert!(
        !s.fake.calls().iter().any(|c| c == "set_selection"),
        "{:?}",
        s.fake.calls()
    );
    assert_eq!(s.selection().events, [1, 2]);
}

/// A refusal set again shows again: its clear timer starts over, so the
/// first one's does not clear the second early.
#[gpui::test]
fn the_same_status_set_again_restarts_its_timer(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let text = "Erase works on controller, program and automation rows.";
    s.model_mut(|d| d.set_status(Some(text.into())));
    assert_eq!(s.status().as_deref(), Some(text));
    s.cx.executor()
        .advance_clock(vizdaw_gpui::shell::STATUS_TIMEOUT - Duration::from_secs(1));
    s.cx.run_until_parked();
    assert_eq!(s.status().as_deref(), Some(text));
    // Set again 5 s in: the first timer fires 1 s later and leaves it.
    s.model_mut(|d| d.set_status(Some(text.into())));
    s.cx.executor().advance_clock(Duration::from_secs(2));
    s.cx.run_until_parked();
    assert_eq!(s.status().as_deref(), Some(text), "shown for 6 s again");
    s.cx.executor()
        .advance_clock(vizdaw_gpui::shell::STATUS_TIMEOUT);
    s.cx.run_until_parked();
    assert_eq!(s.status(), None);
}

// MARK: The loop brace

/// The loop band's y: below `LoopBrace::BAND_TOP`, inside the ruler.
const LOOP_BAND: f32 = 18.;

impl Setup {
    /// The `SetLoopRange` edits sent so far, as (sequence, range).
    fn loop_edits(&self) -> Vec<(u64, Option<TickRange>)> {
        self.fake
            .edits()
            .into_iter()
            .filter_map(|e| match e {
                EditCommand::Sequence {
                    edit: SequenceEdit::SetLoopRange { seq, range },
                } => Some((seq, range)),
                _ => None,
            })
            .collect()
    }

    fn brace(&mut self) -> Option<(TickRange, bool)> {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().brace())
            .unwrap()
    }

    fn set_range(&mut self, range: Option<TickRange>) {
        self.model_mut(|d| {
            assert!(d.set_loop_range(3, range));
        });
    }
}

fn bars(from: i64, to: i64) -> TickRange {
    TickRange {
        start: from,
        end: to,
    }
}

#[gpui::test]
fn a_drag_in_the_loop_band_draws_a_range(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(40., LOOP_BAND), s.at(200., LOOP_BAND));
    s.drag(from, to);
    s.release(to);
    assert_eq!(s.loop_edits(), vec![(3, Some(bars(BAR / 4, 5 * BAR / 4)))]);
    assert_eq!(s.time_range(), None, "the time selection is unchanged");
    assert!(s.locates().is_empty(), "a drag is not a click");
}

#[gpui::test]
fn the_ruler_above_the_band_still_selects_and_a_click_still_locates(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(40., 10.), s.at(200., 10.));
    s.drag(from, to);
    s.release(to);
    assert!(s.loop_edits().is_empty());
    assert_eq!(s.time_range(), Some(bars(BAR / 4, 5 * BAR / 4)));
    let at = s.at(160., LOOP_BAND);
    s.click_at(at);
    assert_eq!(s.locates(), vec![format!("locate({BAR})")]);
    assert!(s.loop_edits().is_empty(), "a click is not a brace");
}

#[gpui::test]
fn a_new_brace_turns_loop_on(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(40., LOOP_BAND), s.at(200., LOOP_BAND));
    s.drag(from, to);
    s.release(to);
    assert_eq!(s.fake.count("set_loop(true)"), 1);
    assert!(s.fake.looped());
    // Loop on: another new brace makes no set_loop call.
    let (from, to) = (s.at(400., LOOP_BAND), s.at(600., LOOP_BAND));
    s.drag(from, to);
    s.release(to);
    assert_eq!(s.loop_edits().len(), 2);
    assert_eq!(s.fake.count("set_loop(true)"), 1);
    assert_eq!(s.fake.count("set_loop(false)"), 0);
}

#[gpui::test]
fn dragging_the_braces_end_changes_only_the_end(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.set_range(Some(bars(BAR, 2 * BAR)));
    // 384 ticks per point: the end is at 320 points.
    let (from, to) = (s.at(320., LOOP_BAND), s.at(480., LOOP_BAND));
    s.drag(from, to);
    s.release(to);
    assert_eq!(s.loop_edits().last(), Some(&(3, Some(bars(BAR, 3 * BAR)))));
    assert_eq!(s.fake.count("set_loop(true)"), 0, "Loop stays off");
    // The whole brace, from its middle (x 400 now), a bar earlier.
    let (from, to) = (s.at(400., LOOP_BAND), s.at(240., LOOP_BAND));
    s.drag(from, to);
    s.release(to);
    assert_eq!(s.loop_edits().last(), Some(&(3, Some(bars(0, 2 * BAR)))));
    assert_eq!(s.fake.count("set_loop(true)"), 0, "Loop stays off");
    assert!(s.locates().is_empty());
}

#[gpui::test]
fn escape_during_a_brace_drag_changes_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(40., LOOP_BAND), s.at(200., LOOP_BAND));
    s.drag(from, to);
    s.keys("escape");
    s.release(to);
    assert!(s.fake.edits().is_empty());
    assert_eq!(s.fake.count("set_loop(true)"), 0);
    assert!(s.locates().is_empty());
}

#[gpui::test]
fn a_brace_drag_changes_only_its_own_sequence(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(40., LOOP_BAND), s.at(200., LOOP_BAND));
    s.drag(from, to);
    s.model_mut(|d| d.select(Some(2)));
    s.release(to);
    assert!(
        s.loop_edits().iter().all(|(seq, _)| *seq != 2),
        "{:?}",
        s.loop_edits()
    );
    assert!(s.loop_edits().is_empty());
}

#[gpui::test]
fn the_brace_draws_in_the_accent_while_looping(cx: &mut TestAppContext) {
    let f = with_blocks();
    f.set_length(3, 4 * BAR);
    let mut s = setup(cx, f);
    assert_eq!(s.brace(), None, "no range, Loop off");
    s.set_range(Some(bars(BAR, 2 * BAR)));
    assert_eq!(
        s.brace(),
        Some((bars(BAR, 2 * BAR), false)),
        "set, Loop off"
    );
    s.model_mut(|d| d.toggle_loop());
    assert_eq!(s.brace(), Some((bars(BAR, 2 * BAR), true)), "set, Loop on");
    s.set_range(None);
    assert_eq!(
        s.brace(),
        Some((bars(0, 4 * BAR), false)),
        "default, dimmed"
    );
    s.model_mut(|d| d.toggle_loop());
    assert_eq!(s.brace(), None, "no range, Loop off");
}

// ---- The ruler's right-click menu (slice s88 Task 12b) ----

const INSERT_TEMPO: &str = "Insert Tempo Change";
const INSERT_METER: &str = "Insert Meter Change";
/// The ruler menu's tempo lane toggle (Task 12), after the insert items.
const SHOW_TEMPO_LANE: &str = "Show Tempo Lane";

impl Setup {
    /// A right press and release at canvas point `at` (the ruler's `y`
    /// is within 0..22).
    fn ruler_right_click(&mut self, at: (f32, f32)) {
        let position = self.at(at.0, at.1);
        self.cx
            .simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// The last chore run: its id, and its `seq` and `tick` arguments.
    fn last_chore(&self) -> Option<(String, i64, i64)> {
        use vizdaw_ffi::control::ControlValue;
        let (id, args) = self.fake.chores_run().last().cloned()?;
        let int = |n: &str| {
            args.iter()
                .find(|a| a.name == n)
                .and_then(|a| match a.value {
                    ControlValue::Int { value } => Some(value),
                    _ => None,
                })
        };
        Some((id, int("seq")?, int("tick")?))
    }

    /// The tick a left click at `x` in the ruler locates to.
    fn click_locates_to(&mut self, x: f32) -> i64 {
        self.fake.clear_calls();
        let at = self.at(x, 10.);
        self.click_at(at);
        let located = self.locates();
        let tick = located
            .last()
            .and_then(|c| c.strip_prefix("locate(")?.strip_suffix(')')?.parse().ok());
        tick.unwrap_or_else(|| panic!("no locate in {located:?}"))
    }
}

#[gpui::test]
fn a_right_click_in_the_ruler_offers_tempo_and_meter(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    for y in [10., 18.] {
        s.fake.clear_calls();
        s.ruler_right_click((120., y));
        assert_eq!(
            menu_items(&mut s),
            [INSERT_TEMPO, INSERT_METER, SHOW_TEMPO_LANE],
            "y {y}"
        );
        assert!(s.locates().is_empty(), "no locate");
        assert!(s.fake.edits().is_empty(), "no edit");
        assert!(s.loop_edits().is_empty(), "no loop edit");
        assert_eq!(s.time_range(), None, "the time selection is unchanged");
        s.keys("escape");
    }
}

#[gpui::test]
fn the_ruler_menu_inserts_where_it_was_opened(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let tick = s.click_locates_to(120.);
    for (item, id, y) in [
        (INSERT_TEMPO, "transport.insert_tempo", 10.),
        (INSERT_METER, "transport.insert_meter", 18.),
    ] {
        s.ruler_right_click((120., y));
        s.click("menuitem", item);
        assert_eq!(s.last_chore(), Some((id.to_owned(), 3, tick)), "{item}");
        assert!(menu_items(&mut s).is_empty(), "it closes");
        let detail = s.model(|d| d.layout().detail.clone()).expect("a detail");
        assert_eq!(detail.kind, DetailEditorKind::List);
        assert_eq!(detail.target, EditorTarget::Sequence { seq: 3 });
    }
}

#[gpui::test]
fn the_ruler_menu_keeps_to_its_sequence(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.ruler_right_click((120., 10.));
    s.model_mut(|d| d.select(Some(2)));
    s.click("menuitem", INSERT_TEMPO);
    assert!(s.fake.chores_run().is_empty());
}

#[gpui::test]
fn escape_closes_the_ruler_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.ruler_right_click((120., 10.));
    assert_eq!(menu_items(&mut s).len(), 3);
    s.keys("escape");
    assert!(menu_items(&mut s).is_empty());
    assert!(s.fake.chores_run().is_empty());
}

#[gpui::test]
fn a_right_click_below_the_ruler_still_opens_the_block_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.right_click(ON_CHORDS);
    let items = menu_items(&mut s);
    assert!(items.contains(&"Open in List".to_owned()), "{items:?}");
    assert!(!items.contains(&INSERT_TEMPO.to_owned()));
}

/// Final review I1: while a pass records, the ruler's menu still opens but
/// both items are disabled, as Transport's are, and a press on one inserts
/// nothing.
#[gpui::test]
fn the_ruler_menus_items_are_disabled_while_recording(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::LaneInputRow;
    let f = with_blocks();
    let mut l = lane_row(30, "Groove", false);
    l.arm = true;
    l.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    f.set_lanes(3, vec![l]);
    let mut s = setup(cx, f);
    s.model_mut(|d| d.toggle_record().unwrap());
    assert!(s.model(|d| d.record().is_recording()));
    s.ruler_right_click((120., 10.));
    let items: Vec<(String, bool)> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .map(|e| (e.label, e.enabled))
        .collect();
    assert_eq!(
        items,
        [
            (INSERT_TEMPO.to_owned(), false),
            (INSERT_METER.to_owned(), false),
            // A view toggle: not a map change, so it stays enabled.
            (SHOW_TEMPO_LANE.to_owned(), true)
        ]
    );
    s.click("menuitem", INSERT_TEMPO);
    assert!(s.fake.chores_run().is_empty());
    s.keys("escape");
    // After Stop they are enabled again.
    s.model_mut(|d| d.toggle_record().unwrap());
    s.ruler_right_click((120., 10.));
    assert!(
        s.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .all(|e| e.enabled)
    );
}

/// Spec §8 C1: a Co-Producer track's row gets the edge, the wash and the
/// two 1-point lines; its automation lane only the edge.
#[test]
fn a_track_row_gets_edge_wash_and_lines_and_a_lane_only_the_edge() {
    use vizdaw_gpui::co_producer_badge::EDGE_WIDTH;
    use vizdaw_gpui::co_producer_mark::{MarkRow, mark_rects};
    let row = Rect {
        x: 0.,
        y: 40.,
        width: 800.,
        height: 60.,
    };
    let t = mark_rects(row, MarkRow::Track);
    assert_eq!(
        t.edge,
        Rect {
            x: 0.,
            y: 40.,
            width: EDGE_WIDTH,
            height: 60.
        }
    );
    assert_eq!(t.wash, Some(row));
    assert_eq!(
        t.lines,
        vec![
            Rect {
                x: 0.,
                y: 40.,
                width: 800.,
                height: 1.
            },
            Rect {
                x: 0.,
                y: 99.,
                width: 800.,
                height: 1.
            }
        ]
    );
    let l = mark_rects(row, MarkRow::AutomationLane);
    assert_eq!(l.edge, t.edge);
    assert!(l.wash.is_none() && l.lines.is_empty());
}

/// The wash is faint in every theme, and the theme table has a value for
/// each of the six.
#[test]
fn the_wash_is_faint_in_every_theme() {
    use vizdaw_gpui::co_producer_mark::wash_alpha;
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let a = wash_alpha(id);
        assert!(a > 0.0 && a <= 0.12, "{id}: {a}");
    }
}

// Slice midi-regions Task 9: region boxes. The scripted session gives
// every MIDI and audio region its own block, as the core does.

/// The demo with Chords (31) holding MIDI region 5 "Verse" over bar 1:
/// notes 1 and 2 in its window, note 3 owned but hidden after it.
fn with_midi_region() -> FakeSession {
    let f = demo_fake();
    let note = |id, tick, pitch| EventRow {
        pitch,
        duration: BAR / 8,
        region: Some(5),
        ..EventRow::blank(id, tick, EventKindRow::Note)
    };
    f.set_events(
        3,
        31,
        vec![
            EventRow {
                duration: BAR,
                region_name: Some("Verse".into()),
                ..EventRow::blank(5, 0, EventKindRow::MidiRegion)
            },
            note(1, 0, 60),
            note(2, BAR / 2, 64),
            note(3, BAR + BAR / 4, 72),
        ],
    );
    f
}

#[gpui::test]
fn a_region_box_draws_its_name(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_midi_region());
    s.window
        .read_with(&s.cx, |v, _| v.arrangement().keep_drawn_waves())
        .unwrap();
    s.redraw(1);
    assert!(
        s.find("button", "MIDI region Verse on Chords, bar 1")
            .is_some(),
        "{:#?}",
        labels(&s.children("group", "Arrangement"))
    );
    let drawn = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().drawn_blocks())
        .unwrap();
    let verse = drawn
        .iter()
        .find(|b| b.label.as_deref() == Some("Verse"))
        .unwrap_or_else(|| panic!("no Verse box in {drawn:#?}"));
    assert_eq!(verse.rect.width, 160.);
    assert_eq!(verse.notes.len(), 2, "the hidden note is not drawn");
    assert!(verse.notes.iter().all(|n| n.max_x() <= verse.rect.max_x()));
}

/// A region box's menu: the detail editors and Make Reference, never the
/// reference items.
fn assert_region_menu(s: &mut Setup, at: (f32, f32)) {
    s.right_click(at);
    let items = menu_items(s);
    // Midi-regions Task 12: Rename…, Mute and Split at Playhead sit
    // between the editors and Make Reference (the full order is
    // `a_midi_region_menu_lists_its_entries_in_order`).
    assert_eq!(
        items[..2],
        ["Open in Piano Roll", "Open in List"],
        "{items:?}"
    );
    assert!(items.iter().any(|i| i == MAKE_REFERENCE), "{items:?}");
    assert!(!items.iter().any(|i| i == RE_POINT_TO), "{items:?}");
    assert_eq!(items.last().map(String::as_str), Some("Delete"));
}

#[gpui::test]
fn a_midi_region_box_menu_offers_the_editors(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_midi_region());
    assert_region_menu(&mut s, ON_CHORDS);
}

#[gpui::test]
fn an_audio_region_box_menu_offers_the_editors(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    assert_region_menu(&mut s, (80., TOP + 24.));
}

#[gpui::test]
fn a_double_click_on_a_region_box_opens_its_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_midi_region());
    s.double_click(ON_CHORDS);
    assert_eq!(
        s.model(|d| d.selected_seq()),
        Some(3),
        "no reference opened"
    );
    // Scoped to the region itself (slice midi-regions Task 14).
    let region = s.model(|d| d.blocks(31)[0].region).unwrap();
    assert_eq!(
        s.model(|d| d.layout().detail.as_ref().map(|d| d.target)),
        Some(EditorTarget::Region {
            seq: 3,
            lane: 31,
            region
        })
    );
    let t = EditorTarget::Region {
        seq: 3,
        lane: 31,
        region,
    };
    assert_eq!(s.model(|d| d.target_range(&t)), Some((0, BAR)));
}

fn shows_block_rule(s: &mut Setup) -> bool {
    s.find("menu", "Blocks").is_some()
}

#[gpui::test]
fn the_block_rule_hides_once_nothing_is_loose(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_midi_region());
    assert!(!shows_block_rule(&mut s), "every note is owned");
}

#[gpui::test]
fn the_block_rule_shows_while_something_is_loose(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    assert!(shows_block_rule(&mut s), "Chords' note 1 is loose");
}

// Slice midi-regions Task 10: trimming region edges.

/// On region 5's right edge (x 160), below the corner band.
const VERSE_RIGHT: (f32, f32) = (158., RULER + 48. + 24.);

impl Setup {
    fn arrange_cursor(&mut self) -> vizdaw_app::arrangement::ArrangeCursor {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().cursor())
            .unwrap()
    }

    fn hover(&mut self, at: (f32, f32)) {
        let at = self.pt(at);
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_pointer_shows_a_trim_over_a_region_edge(cx: &mut TestAppContext) {
    use vizdaw_app::arrangement::{ArrangeCursor, Edge};
    let mut s = setup(cx, with_midi_region());
    s.hover(VERSE_RIGHT);
    assert_eq!(s.arrange_cursor(), ArrangeCursor::Trim(Edge::Right));
    s.hover((2., VERSE_RIGHT.1));
    assert_eq!(s.arrange_cursor(), ArrangeCursor::Trim(Edge::Left));
    s.hover(ON_CHORDS);
    assert_eq!(s.arrange_cursor(), ArrangeCursor::Default);
    // Only the Arrow trims.
    s.model_mut(|d| d.set_tool(Tool::Pencil));
    s.hover(VERSE_RIGHT);
    assert_eq!(s.arrange_cursor(), ArrangeCursor::Default);
}

#[gpui::test]
fn dragging_a_region_edge_trims_it_in_one_step(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_midi_region());
    s.fake.clear_calls();
    // A quarter (40 points) left: the region ends after three quarters.
    s.press_and_move(VERSE_RIGHT, (118., VERSE_RIGHT.1), Modifiers::none());
    let line = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().trim_line())
        .unwrap();
    assert_eq!(line, Some((1, 3 * BAR / 4)), "the live preview");
    s.release_with((118., VERSE_RIGHT.1), Modifiers::none());
    assert_eq!(
        s.drag_calls(),
        ["begin_edit(Trim Region)", "edit_gesture", "end_edit"]
    );
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Region {
            edit: vizdaw_ffi::edit::RegionEdit::Trim {
                region: 5,
                start: 0,
                length: 3 * BAR / 4,
            },
        })
    );
    assert_eq!(s.undo_label().as_deref(), Some("Trim Region"));
    let line = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().trim_line())
        .unwrap();
    assert_eq!(line, None);
}

#[gpui::test]
fn escape_cancels_a_trim(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_midi_region());
    s.fake.clear_calls();
    s.press_and_move(VERSE_RIGHT, (118., VERSE_RIGHT.1), Modifiers::none());
    s.keys("escape");
    assert!(!s.model(|d| d.gesture_open()));
    s.release_with((118., VERSE_RIGHT.1), Modifiers::none());
    assert_eq!(
        s.drag_calls(),
        ["begin_edit(Trim Region)", "edit_gesture", "abort_edit"]
    );
    assert_eq!(s.undo_label(), None);
}

#[gpui::test]
fn a_click_on_a_region_edge_selects_the_region(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_midi_region());
    s.click_with(VERSE_RIGHT, Modifiers::none());
    assert_eq!(s.selection().events, [5]);
}

// Slice midi-regions Task 11: the Split tool.

/// In region 5 (Verse, bar 1 of Chords), at tick 23 808: a quarter and a
/// half and a bit, which snaps (quarters) to the half bar.
const IN_VERSE: (f32, f32) = (62., RULER + 48. + 24.);

#[gpui::test]
fn the_split_tool_marks_and_cuts_the_region_under_a_click(cx: &mut TestAppContext) {
    use vizdaw_app::arrangement::ArrangeCursor;
    use vizdaw_app::editor::Snap;
    use vizdaw_ffi::edit::RegionEdit;
    let mut s = setup(cx, with_midi_region());
    s.model_mut(|d| d.update_layout(|l| l.snap = Snap::default()));
    s.click("button", "Split");
    assert_eq!(s.model(|d| d.tool()), Tool::Split);
    // The pointer marks the cut on the region's row.
    s.hover(IN_VERSE);
    assert_eq!(s.arrange_cursor(), ArrangeCursor::SplitAt(BAR / 2));
    let line = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.arrangement().split_line())
            .unwrap()
    };
    assert_eq!(line(&mut s), Some((1, BAR / 2)));
    s.hover(EMPTY_CHORDS);
    assert_eq!(s.arrange_cursor(), ArrangeCursor::Default);
    assert_eq!(line(&mut s), None);
    // A click cuts there: one command.
    s.fake.clear_calls();
    s.click_with(IN_VERSE, Modifiers::none());
    assert_eq!(
        s.fake.edits(),
        [EditCommand::Region {
            edit: RegionEdit::Split {
                regions: vec![5],
                at: BAR / 2
            },
        }]
    );
    // ⌥-click: pieces of half a bar.
    let mut s = setup(cx, with_midi_region());
    s.model_mut(|d| {
        d.update_layout(|l| l.snap = Snap::default());
        d.set_tool(Tool::Split);
    });
    s.click_with(IN_VERSE, alt());
    assert_eq!(
        s.fake.edits(),
        [EditCommand::Region {
            edit: RegionEdit::SplitEvery {
                region: 5,
                every: BAR / 2
            },
        }]
    );
}

/// MIDI regions Task 18: a looped region draws its repeats as lighter
/// copies after its box, its mini notes moved along; they are no buttons.
#[gpui::test]
fn a_looped_region_draws_lighter_repeats_after_its_box(cx: &mut TestAppContext) {
    let f = with_midi_region();
    let mut rows = {
        use vizdaw_app::session::DocSession;
        f.lane_events(3, 31).unwrap().events
    };
    for r in rows.iter_mut().filter(|r| r.id == 5) {
        r.ref_loops = 3;
    }
    f.set_events(3, 31, rows);
    let mut s = setup(cx, f);
    s.window
        .read_with(&s.cx, |v, _| v.arrangement().keep_drawn_waves())
        .unwrap();
    s.redraw(1);
    let drawn = s
        .window
        .read_with(&s.cx, |v, _| v.arrangement().drawn_blocks())
        .unwrap();
    let verse = drawn
        .iter()
        .find(|b| b.label.as_deref() == Some("Verse"))
        .unwrap_or_else(|| panic!("no Verse box in {drawn:#?}"));
    assert!(!verse.ghost);
    let ghosts: Vec<_> = drawn.iter().filter(|b| b.ghost).collect();
    assert_eq!(ghosts.len(), 2, "two repeats: {drawn:#?}");
    for (k, g) in ghosts.iter().enumerate() {
        let shift = verse.rect.width * (k + 1) as f32;
        assert_eq!(g.rect.x, verse.rect.x + shift, "{k}");
        assert_eq!(g.rect.width, verse.rect.width);
        assert_eq!((g.rect.y, g.rect.height), (verse.rect.y, verse.rect.height));
        assert_eq!(g.label, None, "no name on a repeat");
        let notes: Vec<f32> = g.notes.iter().map(|n| n.x - shift).collect();
        assert_eq!(
            notes,
            verse.notes.iter().map(|n| n.x).collect::<Vec<_>>(),
            "{k}"
        );
    }
    // One button for the region, none for its repeats.
    let buttons = labels(&s.children("group", "Arrangement"));
    assert_eq!(
        buttons
            .iter()
            .filter(|(_, l)| l.starts_with("MIDI region Verse"))
            .count(),
        1,
        "{buttons:#?}"
    );
}

/// Track `lane` hides, by a change from elsewhere.
fn hide(s: &mut Setup, lane: u64) {
    let mut rows = s.fake.lanes_of(3);
    rows.iter_mut().find(|l| l.id == lane).unwrap().hidden = true;
    s.fake.set_lanes(3, rows);
    s.model_mut(|d| {
        let mut next = d.snapshot().clone();
        next.version += 1;
        d.apply(next);
    });
}

/// The button goes down on a region and its track hides before it comes
/// up or moves: the Eraser deletes nothing and no drag opens.
#[gpui::test]
fn a_press_on_a_track_that_hides_edits_nothing(cx: &mut TestAppContext) {
    for (tool, drag) in [(Tool::Eraser, false), (Tool::Arrow, true)] {
        let mut s = setup(cx, with_blocks());
        s.model_mut(|d| d.set_tool(tool));
        let at = s.pt(ON_CHORDS);
        s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        s.cx.run_until_parked();
        hide(&mut s, 31);
        s.fake.clear_calls();
        if drag {
            let to = s.pt((ON_CHORDS.0 + 80., ON_CHORDS.1));
            s.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
            s.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        } else {
            s.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        }
        s.cx.run_until_parked();
        assert!(s.fake.edits().is_empty(), "{tool:?}: {:?}", s.fake.edits());
        assert!(s.drag_calls().is_empty(), "{tool:?}: {:?}", s.drag_calls());
        let said = s.model(|d| d.status().map(str::to_owned));
        assert_eq!(said.as_deref(), Some("Not changed: its track is hidden."));
    }
}

// MARK: Patterns

/// The editor demo with a one-bar pattern, 5, at bar 2 of Groove (30),
/// playing `loops` times.
fn with_pattern(loops: u32) -> FakeSession {
    let f = editor_fake();
    let mut beat = beat_row(5, BAR, 1);
    beat.ref_loops = loops;
    f.set_events(3, 30, vec![beat]);
    f.set_blocks(3, 30, vec![]);
    f
}

impl Setup {
    fn drawn(&mut self) -> Vec<vizdaw_gpui::arrangement::DrawnBlock> {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().keep_drawn_waves())
            .unwrap();
        self.redraw(1);
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().drawn_blocks())
            .unwrap()
    }
}

#[gpui::test]
fn the_box_draws_hits_and_a_pattern_mark(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_pattern(1));
    let drawn = s.drawn();
    let beat = drawn
        .iter()
        .find(|b| b.label.as_deref() == Some("Beat"))
        .unwrap_or_else(|| panic!("no Beat box in {drawn:#?}"));
    assert_eq!(beat.notes.len(), 4, "kick, snare, kick, snare");
    // The mark is a shape: four steps in two rows, inside the box.
    assert_eq!(beat.mark.len(), 4);
    let tops: std::collections::BTreeSet<i32> = beat.mark.iter().map(|m| m.y as i32).collect();
    assert_eq!(tops.len(), 2);
    for m in &beat.mark {
        assert_eq!(m.intersection(&beat.rect), Some(*m), "{m:?}");
    }
    for other in drawn.iter().filter(|b| b.label.as_deref() != Some("Beat")) {
        assert!(other.mark.is_empty(), "{other:?}");
    }
    let buttons = labels(&s.children("group", "Arrangement"));
    assert!(
        buttons.contains(&(
            "button".to_owned(),
            "Pattern Beat on Groove, bar 2".to_owned()
        )),
        "{buttons:#?}"
    );
}

/// D2: the rows start again on each pass, so every pass draws the first
/// pass's hits.
#[gpui::test]
fn loops_draw_the_first_pass_again(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_pattern(3));
    let drawn = s.drawn();
    let first = drawn
        .iter()
        .find(|b| b.label.as_deref() == Some("Beat"))
        .unwrap();
    let ghosts: Vec<_> = drawn.iter().filter(|b| b.ghost).collect();
    assert_eq!(ghosts.len(), 2);
    for (k, g) in ghosts.iter().enumerate() {
        let shift = first.rect.width * (k + 1) as f32;
        assert!(g.mark.is_empty(), "the mark is the region's, once");
        let in_view: Vec<f32> = first
            .notes
            .iter()
            .map(|n| n.x + shift)
            .take(g.notes.len())
            .collect();
        assert!(!g.notes.is_empty());
        assert_eq!(g.notes.iter().map(|n| n.x).collect::<Vec<_>>(), in_view);
    }
}

/// A long looped pattern far out on many tracks: what is drawn is bounded
/// by the view, and the hits are read once.
#[gpui::test]
fn a_long_looped_pattern_far_out_draws_what_shows(cx: &mut TestAppContext) {
    let f = editor_fake();
    let lanes: Vec<_> = (0..40).map(|i| lane_row(30 + i, "T", false)).collect();
    f.set_lanes(3, lanes);
    for i in 0..40 {
        // 5 000 bars of four hits, eight times over.
        let mut beat = beat_row(500 + i, 0, 5_000);
        beat.ref_loops = 8;
        f.set_events(3, 30 + i, vec![beat]);
        f.set_blocks(3, 30 + i, vec![]);
    }
    let mut s = setup(cx, f);
    let reads = s.fake.pattern_reads();
    for _ in 0..40 {
        s.click("button", "Zoom Out");
    }
    let begun = std::time::Instant::now();
    let drawn = s.drawn();
    let took = begun.elapsed();
    let width = f32::from(s.canvas().bounds.size.width);
    let shapes: usize = drawn.iter().map(|b| b.notes.len()).sum();
    let rows = drawn.iter().filter(|b| !b.ghost).count();
    println!("{rows} rows, {shapes} shapes over {width} points in {took:?}");
    assert!(rows > 1);
    // Two pitches a row, at least two points between their shapes.
    assert!(shapes as f32 <= rows as f32 * width, "{shapes}");
    assert_eq!(s.fake.pattern_reads(), reads.max(rows));
}

/// Scrolled past the first pass, the repeats in view still draw its hits.
#[gpui::test]
fn scrolled_repeats_draw_their_hits(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_pattern(12));
    // The pattern starts at 160 points, a pass is 160 long.
    let at = s.at(300., 60.);
    s.scroll(
        at,
        ScrollDelta::Pixels(point(px(-840.), px(0.))),
        Modifiers::none(),
    );
    let width = f32::from(s.canvas().bounds.size.width);
    let drawn = s.drawn();
    let ghosts: Vec<_> = drawn.iter().filter(|b| b.ghost).collect();
    let whole = |r: &Rect| r.x >= 0. && r.x + r.width <= width;
    assert!(ghosts.iter().filter(|g| whole(&g.rect)).count() >= 3);
    for g in &ghosts {
        let xs: Vec<f32> = g.notes.iter().map(|n| (n.x - g.rect.x).round()).collect();
        if whole(&g.rect) {
            assert_eq!(xs, [0., 40., 80., 120.], "{g:?}");
        }
    }
    assert!(
        !drawn.iter().any(|b| b.label.as_deref() == Some("Beat")),
        "the first pass is out of view"
    );
}

/// A repeat that the next region cuts short ends its last hit there too.
#[gpui::test]
fn a_cut_repeat_cuts_its_last_hit(cx: &mut TestAppContext) {
    let f = editor_fake();
    // Over and over until region 6, which starts 500 ticks into the third
    // hit of the second pass.
    let beat = vizdaw_ffi::events::EventRow {
        ref_loops: 0,
        ..beat_row(5, BAR, 1)
    };
    let mut next = beat_row(6, 2 * BAR + BAR / 2 + 500, 1);
    next.pattern = None;
    f.set_events(3, 30, vec![beat, next]);
    f.set_blocks(3, 30, vec![]);
    let mut s = setup(cx, f);
    let drawn = s.drawn();
    let ghosts: Vec<_> = drawn.iter().filter(|b| b.ghost).collect();
    assert_eq!(ghosts.len(), 1, "{drawn:#?}");
    let (cut, notes) = (&ghosts[0].rect, &ghosts[0].notes);
    assert_eq!(notes.len(), 3);
    assert!(notes[2].width < notes[1].width);
    for n in notes {
        assert!(
            n.x + n.width <= cut.x + cut.width + 0.01,
            "{n:?} in {cut:?}"
        );
    }
}
