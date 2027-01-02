//! The Strip Chart in the bottom pane and in the right pane's Controllers
//! view (Swift `S/StripChartPane.swift`, `S/PaneViews.swift:223-235`):
//! Editors › Strip Chart (⌘3), its bar (Mode, Operation, Shape, Curve,
//! Wave, Period Kind, Period, Phase, Step, Track and Rows), the settings
//! saved with the project and a saved last editor, driven through GPUI's
//! test platform with the scripted session.

use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, TouchPhase, VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::arrangement::RULER_HEIGHT;
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, PaneView};
use vizdaw_app::strip_chart::{
    ChartSlot, MAX_ROWS, StripLane, StripMode, StripOp, StripScale, erase_command, line_command,
};
use vizdaw_app::testing::{FakeSession, demo_fake, mixer_fake, roll_fake};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::EditCommand;
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow, EventKindRow, EventRow, SegmentShapeRow,
};
use vizdaw_ffi::modify::{ModifyRow, SelectModeRow};
use vizdaw_ffi::selection::TickRange;
use vizdaw_ffi::strip::{LineOpRow, LineRow, LineShapeRow};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow, RunCommand};

const CHART: &str = "Strip Chart";
const PANE: &str = "Bottom Pane";
const RIGHT: &str = "Right Pane";
const CONTROLLERS_NOTE: &str = "Select a track to see its controllers.";
/// A quarter.
const Q: i64 = 15_360;
const PANE_SLOT: ChartSlot = ChartSlot::Pane;
/// Swift presses at x 0; here 4 points in (tick 384, which the quarter
/// snap takes to 0): the canvas's first 3 points are under the left
/// pane's divider handle.
const START_X: f32 = 4.;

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
    let mut s = Setup {
        fake,
        app,
        window,
        cx: vcx,
    };
    // A 360-point bottom pane, as the roll's tests have.
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 360.));
    s
}

/// The chart on `target`.
fn chart_on(cx: &mut TestAppContext, target: EditorTarget) -> Setup {
    let mut s = setup(cx, roll_fake());
    s.update_model(|d| d.open_detail(target, Some(DetailEditorKind::StripChart)));
    s.cx.run_until_parked();
    s
}

fn chords_chart(cx: &mut TestAppContext) -> Setup {
    chart_on(cx, EditorTarget::Lane { seq: 3, lane: 31 })
}

impl Setup {
    fn doc(&self) -> vizdaw_app::DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn model<R>(&mut self, f: impl FnOnce(&vizdaw_app::DocumentModel) -> R) -> R {
        let doc = self.doc();
        self.app
            .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn update_model(&mut self, f: impl FnOnce(&mut vizdaw_app::DocumentModel)) {
        let doc = self.doc();
        self.app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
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

    fn inside(&mut self, outer: &Element) -> Vec<Element> {
        self.elements()
            .into_iter()
            .filter(|e| e.path.len() > outer.path.len() && e.path.starts_with(&outer.path))
            .collect()
    }

    /// The `role` labelled `label` in the pane group `pane`.
    fn in_pane(&mut self, pane: &str, role: &str, label: &str) -> Option<Element> {
        let p = self.find("group", pane)?;
        self.inside(&p)
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    /// The `role` labelled `label` in the bottom pane.
    fn control(&mut self, role: &str, label: &str) -> Element {
        self.in_pane(PANE, role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in the bottom pane"))
    }

    fn has(&mut self, role: &str, label: &str) -> bool {
        self.in_pane(PANE, role, label).is_some()
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn click_at(&mut self, position: gpui::Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 1,
        });
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let e = self.control(role, label);
        self.click_at(e.bounds.center());
    }

    /// Opens picker `menu` and picks `item`.
    fn pick(&mut self, menu: &str, item: &str) {
        self.click("menu", menu);
        let e = self
            .find("menuitem", item)
            .unwrap_or_else(|| panic!("no menuitem {item:?} in {menu}"));
        self.click_at(e.bounds.center());
    }

    fn value(&mut self, role: &str, label: &str) -> Option<String> {
        self.control(role, label).value
    }

    fn run_menu(&mut self, id: &str) {
        self.cx.dispatch_action(RunCommand::new(id.to_owned()));
        self.cx.run_until_parked();
    }

    /// Window point of chart point `(x, y)` (below the ruler) in the
    /// chart of pane group `pane`.
    fn at_in(&mut self, pane: &str, x: f32, y: f32) -> gpui::Point<Pixels> {
        let o = self
            .in_pane(pane, "group", CHART)
            .unwrap_or_else(|| panic!("no chart in {pane}"))
            .bounds
            .origin;
        point(o.x + px(x), o.y + px(RULER_HEIGHT + y))
    }

    /// The bottom pane's chart point `(x, y)`.
    fn at(&mut self, x: f32, y: f32) -> gpui::Point<Pixels> {
        self.at_in(PANE, x, y)
    }

    fn down(&mut self, at: gpui::Point<Pixels>, m: Modifiers) {
        self.cx.simulate_mouse_down(at, MouseButton::Left, m);
        self.cx.run_until_parked();
    }

    fn move_to(&mut self, at: gpui::Point<Pixels>, m: Modifiers) {
        self.cx.simulate_mouse_move(at, Some(MouseButton::Left), m);
        self.cx.run_until_parked();
    }

    fn up(&mut self, at: gpui::Point<Pixels>, m: Modifiers) {
        self.cx.simulate_mouse_up(at, MouseButton::Left, m);
        self.cx.run_until_parked();
    }

    fn drag(&mut self, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, m: Modifiers) {
        self.down(from, m);
        self.move_to(to, m);
        self.up(to, m);
    }

    /// The wheel over the bottom pane's chart, `dx` points across.
    fn wheel(&mut self, dx: f32) {
        let at = self.at(400., 40.);
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: Default::default(),
        });
        self.cx.run_until_parked();
    }

    /// The labels of the values the bottom pane's chart lists.
    fn value_labels(&mut self) -> Vec<String> {
        let chart = self.control("group", CHART);
        self.inside(&chart)
            .into_iter()
            .filter(|e| e.role == "button")
            .map(|e| e.label)
            .collect()
    }

    /// Opens row `row`'s menu (its title, `menu` "Row ‹n›").
    fn open_row_menu(&mut self, row: usize) {
        let e = self.control("menu", &format!("Row {}", row + 1));
        self.click_at(e.bounds.center());
    }

    fn menuitem(&mut self, label: &str) -> Element {
        self.find("menuitem", label)
            .unwrap_or_else(|| panic!("no menuitem {label:?}"))
    }

    fn last_call(&self) -> Option<String> {
        self.fake.calls().last().cloned()
    }

    fn saved_layout(&mut self, name: &str) -> serde_json::Value {
        let path = std::env::temp_dir().join(name);
        let doc = self.doc();
        self.app
            .update(&mut self.cx, |a, _| a.save_as(doc, &path))
            .expect("saved");
        serde_json::from_str(&self.fake.layout().expect("a stored layout")).unwrap()
    }
}

#[gpui::test]
fn editors_strip_chart_opens_the_chart(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    assert!(s.find("group", CHART).is_none());
    s.keys("secondary-3");
    assert_eq!(s.model(|d| d.detail_kind_name()), "strip_chart");
    assert!(s.in_pane(PANE, "group", CHART).is_some(), "the chart shows");
    assert!(s.has("text", "Rows: 1"));
    assert_eq!(s.value("menu", "Shape").as_deref(), Some("Straight"));
    // Swift's default step, a 32nd (`M/StripChart.swift:92,240`).
    assert_eq!(s.value("menu", "Step").as_deref(), Some("1/32"));
    assert!(s.control("button", "Draw").selected);
    assert!(!s.control("button", "Modify").selected);
}

#[gpui::test]
fn the_bar_shows_only_the_pickers_its_mode_uses(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    assert!(!s.has("menu", "Operation"), "Draw has no operation");
    s.click("button", "Erase");
    assert!(!s.has("menu", "Shape"), "Erase draws no shape");
    assert!(s.has("menu", "Step"));
    s.click("button", "Modify");
    assert!(s.has("menu", "Operation"));
    assert!(s.has("menu", "Shape"));
    s.pick("Operation", "Compress");
    assert_eq!(s.value("menu", "Operation").as_deref(), Some("Compress"));
    assert!(!s.has("menu", "Shape"), "Compress draws no shape");
    s.click("button", "Draw");
    assert!(!s.has("menu", "Curve"));
    s.pick("Shape", "Curved");
    assert_eq!(s.value("menu", "Curve").as_deref(), Some("Ease Out"));
    s.pick("Shape", "Oscillator");
    assert!(!s.has("menu", "Curve"));
    for picker in ["Wave", "Period Kind", "Period", "Phase"] {
        assert!(s.has("menu", picker), "{picker}");
    }
    assert_eq!(s.value("menu", "Period").as_deref(), Some("1/4"));
    s.pick("Period Kind", "Clock");
    assert_eq!(s.value("menu", "Period").as_deref(), Some("500 ms"));
    s.pick("Phase", "90°");
    assert_eq!(s.model(|d| d.strip_settings().phase), 250);
}

#[gpui::test]
fn bar_changes_are_saved_with_the_project(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.click("button", "Modify");
    let saved = s.saved_layout("vizdaw-strip-chart-bar.vizdaw");
    assert_eq!(saved["stripChart"]["mode"], "modify");
}

#[gpui::test]
fn a_sequence_target_shows_the_track_menu(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    assert!(!s.has("menu", "Track"), "a track target has no menu");
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::StripChart),
        )
    });
    assert_eq!(s.value("menu", "Track").as_deref(), Some("Groove"));
    s.pick("Track", "Bass");
    assert_eq!(s.model(|d| d.strip_lane(ChartSlot::Pane)), Some((3, 32)));
    assert_eq!(s.value("menu", "Track").as_deref(), Some("Bass"));
}

#[gpui::test]
fn the_rows_stepper_adds_and_removes_rows(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    assert!(!s.control("button", "Decrease Rows").enabled);
    assert!(s.control("button", "Increase Rows").enabled);
    s.click("button", "Increase Rows");
    assert!(s.has("text", "Rows: 2"));
    assert_eq!(s.model(|d| d.strip_rows(ChartSlot::Pane).len()), 2);
    for _ in 2..MAX_ROWS {
        s.click("button", "Increase Rows");
    }
    assert!(s.has("text", &format!("Rows: {MAX_ROWS}")));
    assert!(!s.control("button", "Increase Rows").enabled);
    s.click("button", "Increase Rows");
    assert_eq!(s.model(|d| d.strip_rows(ChartSlot::Pane).len()), MAX_ROWS);
    s.click("button", "Decrease Rows");
    assert_eq!(
        s.model(|d| d.strip_rows(ChartSlot::Pane).len()),
        MAX_ROWS - 1
    );
    assert!(s.control("button", "Increase Rows").enabled);
}

#[gpui::test]
fn the_controllers_pane_shows_the_focused_tracks_chart(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    s.run_menu("ui.toggle_right");
    assert!(s.in_pane(RIGHT, "text", CONTROLLERS_NOTE).is_some());
    assert!(s.in_pane(RIGHT, "group", CHART).is_none());
    s.update_model(|d| d.select_track(31, false));
    assert!(s.in_pane(RIGHT, "text", CONTROLLERS_NOTE).is_none());
    assert!(s.in_pane(RIGHT, "group", CHART).is_some(), "the chart");
    assert!(
        s.in_pane(RIGHT, "text", "Rows: 1").is_some(),
        "with its bar"
    );
    // The bottom pane's chart is not open.
    assert!(s.in_pane(PANE, "group", CHART).is_none());
}

/// A song saved with the Strip Chart as its last editor: a block's
/// double-click opens it.
#[gpui::test]
fn a_saved_strip_chart_last_editor_opens_the_chart(cx: &mut TestAppContext) {
    let fake = roll_fake();
    fake.set_layout(Some(r#"{"lastKind":"stripChart"}"#));
    let mut s = setup(cx, fake);
    let block = s
        .find("button", "Block on Chords, bar 1, 1 event")
        .expect("the block")
        .bounds;
    let at = block.center();
    for count in [1, 2] {
        s.cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse: false,
        });
        s.cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
        });
    }
    s.cx.run_until_parked();
    assert_eq!(s.model(|d| d.detail_kind_name()), "strip_chart");
    assert!(s.in_pane(PANE, "group", CHART).is_some());
}

// MARK: Strokes, the row menu and the tree (Swift `T/StripChartViewTests.swift`)

/// Row 0's scale: one velocity row, 96 points tall.
fn velocity_scale() -> StripScale {
    StripScale::new(StripLane::Velocity.range(), 0., 96.)
}

#[gpui::test]
fn a_drag_in_draw_mode_sets_velocities_along_the_line(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.fake.clear_calls();
    let (from, to) = (s.at(START_X, 30.), s.at(160., 48.));
    s.drag(from, to, Modifiers::none());
    let sc = velocity_scale();
    let line = LineRow {
        from: 0,
        to: Q,
        start: sc.value_at(30.),
        end: sc.value_at(48.),
        step: Q / 8,
        shape: LineShapeRow::Straight,
    };
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&line_command(
            StripLane::Velocity,
            LineOpRow::Set,
            line,
            false
        ))
    );
    let calls = s.fake.calls();
    assert_eq!(
        calls.first().map(String::as_str),
        Some("begin_edit(Change Velocity)")
    );
    assert_eq!(calls.last().map(String::as_str), Some("end_edit"));
    assert!(s.model(|d| d.strip_stroke(PANE_SLOT).is_none()));
}

#[gpui::test]
fn a_click_in_draw_mode_draws_one_point(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    let at = s.at(165., 48.);
    s.down(at, Modifiers::none());
    s.up(at, Modifiers::none());
    match s.fake.gesture_edits().last() {
        Some(EditCommand::SelectAndModify {
            modify: Some(ModifyRow::Line { line, .. }),
            ..
        }) => assert_eq!((line.from, line.to), (Q, Q), "snapped to the quarter"),
        other => panic!("no line: {other:?}"),
    }
}

/// B-012: a click on the Velocity row between the chords' two notes sets
/// the nearer one's; with both scrolled out of view it sends nothing.
#[gpui::test]
fn a_velocity_click_sets_the_nearest_note_in_view(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.fake.clear_calls();
    // Tick 31 680, snapped to 2 quarters, where no note starts; the
    // nearest note is the second, at Q.
    let at = s.at(330., 48.);
    s.down(at, Modifiers::none());
    s.up(at, Modifiers::none());
    match s.fake.gesture_edits().last() {
        Some(EditCommand::SelectAndModify {
            modify: Some(ModifyRow::Line { line, op, .. }),
            ..
        }) => {
            assert_eq!(*op, LineOpRow::Set);
            assert_eq!((line.from, line.to), (Q, Q), "the second note");
        }
        other => panic!("no line: {other:?}"),
    }
    // Two quarters on (320 points at 96 ticks a point): neither note.
    s.wheel(-320.);
    s.fake.clear_calls();
    let at = s.at(330., 48.);
    s.down(at, Modifiers::none());
    s.up(at, Modifiers::none());
    let edits: Vec<_> = s
        .fake
        .calls()
        .into_iter()
        .filter(|c| c.contains("edit"))
        .collect();
    assert!(edits.is_empty(), "{edits:?}");
    assert!(s.model(|d| d.gesture().is_none() && d.strip_stroke(PANE_SLOT).is_none()));
}

#[gpui::test]
fn escape_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    let (from, to) = (s.at(START_X, 30.), s.at(160., 48.));
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    assert!(s.model(|d| d.gesture().is_some()));
    s.keys("escape");
    assert_eq!(s.last_call().as_deref(), Some("abort_edit"));
    assert!(s.model(|d| d.gesture().is_none() && d.strip_stroke(PANE_SLOT).is_none()));
    // The release that follows sends nothing.
    let n = s.fake.calls().len();
    s.up(to, Modifiers::none());
    assert_eq!(s.fake.calls().len(), n);
}

#[gpui::test]
fn modify_mode_reads_the_operations_amount(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.update_model(|d| {
        d.update_strip_settings(|x| {
            x.mode = StripMode::Modify;
            x.op = StripOp::Scale;
        })
    });
    // Right of the row's title (a press there opens its menu).
    let (from, to) = (s.at(220., 3.), s.at(330., 93.));
    s.drag(from, to, Modifiers::alt());
    match s.fake.gesture_edits().last() {
        Some(EditCommand::SelectAndModify {
            mode,
            modify: Some(ModifyRow::Line { op, line, .. }),
            ..
        }) => {
            assert_eq!((*op, *mode), (LineOpRow::Scale, SelectModeRow::Refine));
            assert_eq!((line.start, line.end), (200, 0), "top 200 %, bottom 0 %");
            assert_eq!((line.from, line.to), (Q, 2 * Q));
        }
        other => panic!("no line: {other:?}"),
    }
}

#[gpui::test]
fn an_erase_drag_deletes_the_rows_series(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.update_model(|d| {
        d.set_strip_row(PANE_SLOT, 0, StripLane::Controller(7));
        d.update_strip_settings(|x| x.mode = StripMode::Erase);
    });
    s.fake.clear_calls();
    let (from, to) = (s.at(220., 30.), s.at(320., 40.));
    s.drag(from, to, Modifiers::none());
    assert_eq!(
        s.fake.gesture_edits().last(),
        erase_command(StripLane::Controller(7), Q, 2 * Q).as_ref()
    );
    let calls = s.fake.calls();
    assert_eq!(
        calls.first().map(String::as_str),
        Some("begin_edit(Erase Events)")
    );
    assert_eq!(calls.last().map(String::as_str), Some("end_edit"));
}

/// Review Focus 1.
#[gpui::test]
fn escape_before_the_dead_zone_sends_nothing(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.fake.clear_calls();
    let (from, to) = (s.at(220., 30.), s.at(221., 31.));
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    s.keys("escape");
    let edits: Vec<_> = s
        .fake
        .calls()
        .into_iter()
        .filter(|c| c.contains("edit"))
        .collect();
    assert!(edits.is_empty(), "{edits:?}");
    assert!(s.model(|d| d.gesture().is_none() && d.strip_stroke(PANE_SLOT).is_none()));
}

/// A stroke held at `(220, 30)` → `(320, 48)` in the bottom pane's chart,
/// its gesture open.
fn mid_stroke(s: &mut Setup) -> gpui::Point<Pixels> {
    let (from, to) = (s.at(220., 30.), s.at(320., 48.));
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    assert!(s.model(|d| d.gesture().is_some()));
    to
}

/// Review Focus 1: the detail switched to another editor, and the bottom
/// pane switched to another view while its detail stays a Strip Chart.
#[gpui::test]
fn leaving_the_pane_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    let to = mid_stroke(&mut s);
    s.update_model(|d| d.show_detail(DetailEditorKind::List));
    assert_eq!(s.last_call().as_deref(), Some("abort_edit"));
    assert!(s.model(|d| d.gesture().is_none() && d.strip_stroke(PANE_SLOT).is_none()));
    let n = s.fake.calls().len();
    s.up(to, Modifiers::none());
    assert_eq!(s.fake.calls().len(), n, "the release sends nothing");
}

#[gpui::test]
fn another_bottom_view_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    let to = mid_stroke(&mut s);
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.view = PaneView::Mixer));
    assert_eq!(
        s.model(|d| d.detail_kind_name()),
        "strip_chart",
        "the detail stays"
    );
    assert_eq!(s.last_call().as_deref(), Some("abort_edit"));
    assert!(s.model(|d| d.gesture().is_none() && d.strip_stroke(PANE_SLOT).is_none()));
    let n = s.fake.calls().len();
    s.up(to, Modifiers::none());
    assert_eq!(s.fake.calls().len(), n, "the release sends nothing");
}

/// Review Focus 1: the window losing the keyboard.
#[gpui::test]
fn losing_the_window_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    mid_stroke(&mut s);
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert_eq!(s.last_call().as_deref(), Some("abort_edit"));
    assert!(s.model(|d| d.gesture().is_none() && d.strip_stroke(PANE_SLOT).is_none()));
}

/// `roll_fake`'s notes have velocity `0x8000` (64), as Swift's fake.
#[gpui::test]
fn the_tree_reads_each_value(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    assert_eq!(
        s.value_labels(),
        ["Velocity 64, bar 1 beat 1", "Velocity 64, bar 1 beat 2"]
    );
    assert_eq!(s.value("menu", "Row 1").as_deref(), Some("Velocity"));
}

#[gpui::test]
fn the_tree_reads_the_values_on_screen(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    // Two quarters on (320 points at 96 ticks a point): neither note.
    s.wheel(-320.);
    assert_eq!(
        s.window
            .read_with(&s.cx, |v, _| v.strip_chart(PANE_SLOT).axis().origin())
            .unwrap(),
        2 * Q
    );
    assert!(s.value_labels().is_empty());
    // Back to half a quarter: only the second.
    s.wheel(240.);
    assert_eq!(s.value_labels(), ["Velocity 64, bar 1 beat 2"]);
}

#[gpui::test]
fn the_row_menu_lists_every_kind(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.open_row_menu(0);
    for t in [
        "Velocity",
        "Release Velocity",
        "Length",
        "Controller",
        "Pitch Bend",
        "Channel Pressure",
        "Poly Pressure",
        "Program",
        "Tempo",
        "Automation",
        "Add Row",
        "Remove Row",
    ] {
        assert!(s.find("menuitem", t).is_some(), "{t}");
    }
    assert!(
        s.menuitem("Velocity").selected,
        "the current lane is checked"
    );
    assert!(s.menuitem("Add Row").enabled);
    assert!(!s.menuitem("Remove Row").enabled, "one row stays");
    assert!(
        s.find("menuitem", "MIDI Learn").is_none(),
        "not an automation row"
    );
    let tempo = s.menuitem("Tempo").bounds.center();
    s.click_at(tempo);
    assert_eq!(s.model(|d| d.strip_rows(PANE_SLOT)), [StripLane::Tempo]);
    assert!(s.find("menuitem", "Tempo").is_none(), "the menu closed");
}

#[gpui::test]
fn the_row_menus_submenus_open_along_their_path(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.open_row_menu(0);
    let c = s.menuitem("Controller").bounds.center();
    s.click_at(c);
    assert!(s.find("menuitem", "Controller 7 (Volume)").is_some());
    let r = s.menuitem("96\u{2013}127").bounds.center();
    s.click_at(r);
    let item = s.menuitem("Controller 100").bounds.center();
    s.click_at(item);
    assert_eq!(
        s.model(|d| d.strip_rows(PANE_SLOT)),
        [StripLane::Controller(100)]
    );
    s.open_row_menu(0);
    let p = s.menuitem("Poly Pressure").bounds.center();
    s.click_at(p);
    assert!(s.find("menuitem", "C4\u{2013}B4").is_some(), "octaves");
}

/// Review Focus 4.
#[gpui::test]
fn an_empty_automation_menu_says_why(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    s.fake.set_call_error(
        "mixer",
        Some(VizError::Busy {
            message: "busy".into(),
        }),
    );
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::StripChart),
        )
    });
    s.open_row_menu(0);
    let auto = s.menuitem("Automation");
    assert!(!auto.enabled);
    assert!(
        auto.value.as_deref().is_some_and(|v| v.contains("busy")),
        "{:?}",
        auto.value
    );
}

/// Review Focus 4: a 20-move stroke and its frames read the mixer at most
/// once (an automation row draws with the targets' names every frame).
/// `roll_fake`, as Swift's test: with `mixer_fake` the window's own mixer
/// (the Channel Strip pane) refetches as the selection moves to the
/// stroke's track, which is not the chart's read.
#[gpui::test]
fn a_stroke_loads_the_automation_targets_once(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::StripChart),
        );
    });
    s.update_model(|d| {
        d.add_strip_row(PANE_SLOT);
        d.set_strip_row(
            PANE_SLOT,
            1,
            StripLane::Automation(AutomationTargetRow::StripFader { strip: 1 }),
        );
    });
    assert_eq!(s.model(|d| d.strip_rows(PANE_SLOT).len()), 2);
    // The stroke's track is selected first: a track picked selects its
    // strip, reading the mixer once, which is not the chart's read.
    s.update_model(|d| d.select_track(31, false));
    let before = s.fake.mixer_reads();
    let from = s.at(START_X, 30.);
    s.down(from, Modifiers::none());
    for i in 1..=20 {
        let at = s.at(i as f32 * 8., 30. + i as f32);
        s.move_to(at, Modifiers::none());
    }
    let reads = s.fake.mixer_reads() - before;
    let to = s.at(160., 50.);
    s.up(to, Modifiers::none());
    assert!(s.fake.gesture_edits().len() > 1, "the stroke drew");
    // The stroke's frames; the snapshot its release makes is a new
    // version, read once after it.
    assert!(reads <= 1, "{reads} reads");
}

#[gpui::test]
fn midi_learn_on_an_automation_row(cx: &mut TestAppContext) {
    let mut s = setup(cx, mixer_fake());
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::StripChart),
        );
    });
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    s.update_model(|d| d.set_strip_row(PANE_SLOT, 0, StripLane::Automation(fader)));
    s.open_row_menu(0);
    let learn = s.menuitem("MIDI Learn").bounds.center();
    s.click_at(learn);
    assert_eq!(s.fake.learn_targets(), [fader]);
}

/// The right pane's Controllers chart draws on the focused track, and
/// leaves the bottom pane's detail alone.
#[gpui::test]
fn a_controllers_chart_stroke_draws_on_the_focused_track(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    s.run_menu("ui.toggle_right");
    s.update_model(|d| d.select_track(31, false));
    let detail = s.model(|d| d.layout().detail.clone());
    s.fake.clear_calls();
    let (from, to) = (s.at_in(RIGHT, START_X, 30.), s.at_in(RIGHT, 160., 48.));
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    let lanes: Vec<_> = s.model(|d| d.gesture().unwrap().lanes.iter().copied().collect());
    assert_eq!(lanes, [(3, 31)]);
    s.up(to, Modifiers::none());
    let sc = velocity_scale();
    let line = LineRow {
        from: 0,
        to: Q,
        start: sc.value_at(30.),
        end: sc.value_at(48.),
        step: Q / 8,
        shape: LineShapeRow::Straight,
    };
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&line_command(
            StripLane::Velocity,
            LineOpRow::Set,
            line,
            false
        ))
    );
    assert_eq!(s.last_call().as_deref(), Some("end_edit"));
    assert_eq!(s.model(|d| d.layout().detail.clone()), detail);
}

/// Carried item 5: the right pane stops showing Controllers mid-stroke.
#[gpui::test]
fn a_controllers_stroke_ends_when_the_view_goes(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    s.run_menu("ui.toggle_right");
    s.update_model(|d| d.select_track(31, false));
    let (from, to) = (s.at_in(RIGHT, START_X, 30.), s.at_in(RIGHT, 160., 48.));
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    assert!(s.model(|d| d.gesture().is_some()));
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().right.view = PaneView::Sequences));
    assert_eq!(s.last_call().as_deref(), Some("abort_edit"));
    assert!(s.model(|d| d.gesture().is_none() && d.strip_stroke(ChartSlot::Controllers).is_none()));
}

/// Slice 10c Task 7: in Exact Mode a stroke's release puts the preview
/// back and opens the document's Select and Modify panel with its line.
#[gpui::test]
fn an_exact_stroke_opens_the_panel_with_its_line(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    s.update_model(|d| {
        d.set_exact_mode(true);
        d.set_strip_row(PANE_SLOT, 0, StripLane::Controller(7));
    });
    s.fake.clear_calls();
    let (from, to) = (s.at(START_X, 30.), s.at(160., 48.));
    s.drag(from, to, Modifiers::none());
    assert!(s.fake.edits().is_empty(), "no edit was applied");
    assert!(s.model(|d| d.gesture().is_none() && d.snapshot().undo_label.is_none()));
    let doc = s.doc();
    let panels = s.app.read_with(&s.cx, |a, _| {
        a.windows()
            .iter()
            .filter(|w| w.doc == doc && w.kind == vizdaw_gpui::WindowKind::ModifyPanel)
            .count()
    });
    assert_eq!(panels, 1, "the panel opened");
    let op = s.model(|d| d.select_modify().config.modify.op.clone());
    match op {
        ModifyRow::Line { target, op, line } => {
            assert_eq!(target, StripLane::Controller(7).line_target());
            assert_eq!(op, LineOpRow::Draw);
            assert_eq!((line.from, line.to), (0, Q));
        }
        other => panic!("no line in the panel: {other:?}"),
    }
}

// MARK: Curved segments

/// An automation point of `target` at `tick`.
fn auto_point(id: u64, tick: i64, target: AutomationTargetRow, v: f64) -> EventRow {
    EventRow {
        automation: Some(AutomationRow {
            target,
            value: v,
            shape: SegmentShapeRow::Straight,
        }),
        value: (v * f64::from(u32::MAX)).round() as i64,
        duration: 0,
        ..EventRow::blank(id, tick, EventKindRow::Automation)
    }
}

/// The bottom pane's chart showing `target`'s points in row 0.
fn auto_chart(
    cx: &mut TestAppContext,
    target: AutomationTargetRow,
    shape: SegmentShapeRow,
    values: (f64, f64),
) -> Setup {
    let mut s = setup(cx, roll_fake());
    let mut first = auto_point(1, 0, target, values.0);
    first.automation.as_mut().unwrap().shape = shape;
    s.fake
        .set_events(3, 30, vec![first, auto_point(2, Q, target, values.1)]);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 30 },
            Some(DetailEditorKind::StripChart),
        )
    });
    s.update_model(|d| d.set_strip_row(PANE_SLOT, 0, StripLane::Automation(target)));
    s
}

impl Setup {
    /// The window point at tick `tick`, mid-way down row 0.
    fn at_tick(&mut self, tick: i64) -> gpui::Point<Pixels> {
        let x = self
            .window
            .read_with(&self.cx, |v, _| v.strip_chart(PANE_SLOT).axis().x(tick))
            .unwrap();
        let h = self.model(|d| d.strip_settings().row_height as f32);
        self.at(x, h / 2.)
    }

    /// The chart x of `tick`.
    fn tick_x(&mut self, tick: i64) -> f32 {
        self.window
            .read_with(&self.cx, |v, _| v.strip_chart(PANE_SLOT).axis().x(tick))
            .unwrap()
    }

    fn right_click(&mut self, at: gpui::Point<Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.cx.run_until_parked();
    }
}

const SHAPE_LABELS: [&str; 5] = ["Straight", "Ease In", "Ease Out", "S-Curve", "Hold"];

#[gpui::test]
fn strip_chart_right_click_opens_shape_menu(cx: &mut TestAppContext) {
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    let mut s = auto_chart(cx, fader, SegmentShapeRow::Straight, (0.2, 0.8));
    let between = s.at_tick(Q / 2);
    s.right_click(between);
    for label in SHAPE_LABELS {
        assert!(s.menuitem(label).enabled, "{label} is enabled");
    }
    s.fake.clear_calls();
    let ease_out = s.menuitem("Ease Out").bounds.center();
    s.click_at(ease_out);
    assert_eq!(
        s.fake.edits(),
        vec![EditCommand::Event {
            edit: vizdaw_ffi::edit::EventEdit::SetShape {
                events: vec![1],
                shape: SegmentShapeRow::EaseOut { bend: 500 },
            },
        }]
    );
    assert!(s.find("menuitem", "Ease Out").is_none(), "the menu closed");
}

#[gpui::test]
fn strip_chart_right_click_outside_a_segment_shows_nothing(cx: &mut TestAppContext) {
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    let mut s = auto_chart(cx, fader, SegmentShapeRow::Straight, (0.2, 0.8));
    // After the last point.
    let after = s.at_tick(Q * 2);
    s.right_click(after);
    assert!(s.find("menuitem", "Straight").is_none());
    // On the row's title, and in the ruler.
    let title = s.control("menu", "Row 1").bounds.center();
    s.right_click(title);
    assert!(s.find("menuitem", "Straight").is_none());
    let o = s.control("group", CHART).bounds.origin;
    s.right_click(point(o.x + px(Q as f32 / 10.), o.y + px(5.)));
    assert!(s.find("menuitem", "Straight").is_none());
}

#[gpui::test]
fn strip_chart_shape_menu_disabled_on_mute(cx: &mut TestAppContext) {
    let mute = AutomationTargetRow::StripMute { strip: 1 };
    let mut s = auto_chart(cx, mute, SegmentShapeRow::Straight, (0.0, 1.0));
    let between = s.at_tick(Q / 2);
    s.right_click(between);
    s.fake.clear_calls();
    for label in SHAPE_LABELS {
        assert!(!s.menuitem(label).enabled, "{label} is greyed out");
    }
    let item = s.menuitem("Hold").bounds.center();
    s.click_at(item);
    assert!(s.fake.edits().is_empty());
}

#[gpui::test]
fn strip_chart_draws_curve_points(cx: &mut TestAppContext) {
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    let mut s = auto_chart(cx, fader, SegmentShapeRow::EaseIn { bend: 500 }, (0.2, 0.8));
    let curve = s
        .window
        .read_with(&s.cx, |v, _| v.strip_chart(PANE_SLOT).drawn_curve(0))
        .unwrap()
        .expect("a curve");
    assert!(curve.len() > 2, "{} vertices", curve.len());
    // An ease in stays low at first: at the middle it is under the chord
    // (a larger y).
    let (a, b) = (s.tick_x(0), s.tick_x(Q));
    let mid = curve
        .iter()
        .min_by(|p, q| {
            (p.0 - (a + b) / 2.)
                .abs()
                .total_cmp(&(q.0 - (a + b) / 2.).abs())
        })
        .unwrap();
    let y_at = |x: f32| curve.iter().find(|p| p.0 == x).map(|p| p.1).unwrap();
    let chord = (y_at(a) + y_at(b)) / 2.;
    assert!(mid.1 > chord + 1., "mid {} chord {chord}", mid.1);
}

/// A right-click on an unselected note's velocity bar selects the note, so
/// the Modify menu acts on it; one on a selected bar or away from the bars
/// keeps the selection.
#[gpui::test]
fn a_right_click_selects_the_note_under_it(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    let selected = |s: &mut Setup| s.model(|d| d.selection().events.clone());
    let second = s.at_tick(Q) + point(px(2.), px(0.));
    s.right_click(second);
    assert_eq!(selected(&mut s), [2]);
    let lanes: Vec<u64> = s.model(|d| d.selection().lanes.iter().map(|l| l.lane).collect());
    assert_eq!(lanes, [31]);
    s.keys("escape");
    let away = s.at_tick(2 * Q);
    s.right_click(away);
    assert_eq!(selected(&mut s), [2], "no note there");
    s.keys("escape");
    s.update_model(|d| {
        let mut sel = d.selection().clone();
        sel.events = vec![1, 2];
        d.set_selection(sel);
    });
    s.right_click(second);
    assert_eq!(selected(&mut s), [1, 2], "a selected note");
}

// ---- The loop brace in the ruler ----

/// The `SetLoopRange` edits `f` was sent, as (sequence, range).
fn loop_edits(f: &FakeSession) -> Vec<(u64, Option<TickRange>)> {
    f.edits()
        .into_iter()
        .filter_map(|e| match e {
            EditCommand::Sequence {
                edit: vizdaw_ffi::edit::SequenceEdit::SetLoopRange { seq, range },
            } => Some((seq, range)),
            _ => None,
        })
        .collect()
}

impl Setup {
    /// Window point in the ruler's loop band at canvas x `x`.
    fn loop_band(&mut self, x: f32) -> gpui::Point<Pixels> {
        self.at(x, 18. - RULER_HEIGHT)
    }
}

/// The bottom of the ruler is the loop band, as in the arrangement: a drag
/// there draws the loop and turns Loop on, an end drags alone, a click
/// still locates, and Escape drops the drag.
#[gpui::test]
fn the_strip_charts_ruler_shows_and_edits_the_loop(cx: &mut TestAppContext) {
    let mut s = chords_chart(cx);
    let brace = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.strip_chart(PANE_SLOT).loop_brace())
            .unwrap()
    };
    assert_eq!(brace(&mut s), None, "no range, Loop off");
    let before = s.model(|d| d.selection().clone());
    let (from, to) = (s.loop_band(40.), s.loop_band(400.));
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    let (making, bright) = brace(&mut s).expect("the drag shows");
    assert!(bright && making.end > making.start);
    assert!(loop_edits(&s.fake).is_empty(), "not before the release");
    s.up(to, Modifiers::none());
    assert_eq!(loop_edits(&s.fake), [(3, Some(making))]);
    assert!(s.fake.looped(), "a new brace turns Loop on");
    assert_eq!(
        s.model(|d| d.selection().clone()),
        before,
        "nothing selected"
    );
    assert_eq!(brace(&mut s), Some((making, true)));

    // The end alone.
    let end = s
        .window
        .read_with(&s.cx, |v, _| v.strip_chart(PANE_SLOT).axis().x(making.end))
        .unwrap();
    let (from, to) = (s.loop_band(end), s.loop_band(end + 200.));
    s.drag(from, to, Modifiers::none());
    let (now, _) = brace(&mut s).unwrap();
    assert_eq!(now.start, making.start);
    assert!(now.end > making.end);
    assert_eq!(loop_edits(&s.fake).last(), Some(&(3, Some(now))));

    // Escape drops a drag; a click locates.
    let (from, to) = (s.loop_band(40.), s.loop_band(300.));
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    s.keys("escape");
    s.up(to, Modifiers::none());
    assert_eq!(loop_edits(&s.fake).len(), 2);
    assert_eq!(brace(&mut s), Some((now, true)));
    s.fake.clear_calls();
    s.down(from, Modifiers::none());
    s.up(from, Modifiers::none());
    assert!(s.fake.calls().iter().any(|c| c.starts_with("locate(")));
    assert_eq!(loop_edits(&s.fake).len(), 2);
}

// ---- Option-drag bends a segment (owner, 2026-12-25) ----

fn option() -> Modifiers {
    Modifiers {
        alt: true,
        ..Modifiers::none()
    }
}

/// On an automation row an Option drag bends the segment, drawn as it goes
/// and one edit at the release, as in the arrangement's lanes.
#[gpui::test]
fn an_option_drag_on_an_automation_row_bends_its_segment(cx: &mut TestAppContext) {
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    let mut s = auto_chart(cx, fader, SegmentShapeRow::Straight, (0.2, 0.8));
    let curve = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.strip_chart(PANE_SLOT).drawn_curve(0))
            .unwrap()
    };
    let straight = curve(&mut s);
    s.fake.clear_calls();
    let from = s.at_tick(Q / 2);
    let to = point(from.x, from.y - px(20.));
    s.down(from, option());
    s.move_to(to, option());
    assert_ne!(curve(&mut s), straight, "the curve shows while dragging");
    assert!(
        s.fake.edits().is_empty(),
        "nothing is sent before the release"
    );
    s.up(to, option());
    let edits = s.fake.edits();
    let [
        EditCommand::Event {
            edit:
                vizdaw_ffi::edit::EventEdit::SetShape {
                    events,
                    shape: SegmentShapeRow::EaseOut { bend },
                },
        },
    ] = edits.as_slice()
    else {
        panic!("one shape edit: {edits:?}");
    };
    assert_eq!(events, &[1]);
    assert!((1..=1000).contains(bend));

    // Escape drops it.
    s.down(from, option());
    s.move_to(to, option());
    s.keys("escape");
    s.up(to, option());
    assert_eq!(s.fake.edits().len(), 1, "escape");
    // A click, and a drag after the last point, do nothing.
    s.drag(from, from, option());
    let (a, b) = (s.at_tick(2 * Q), s.at_tick(3 * Q));
    s.drag(a, b, option());
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
    assert!(s.model(|d| !d.gesture_open()));
}

/// On a locked track nothing bends, and one press says so once.
#[gpui::test]
fn an_option_drag_on_a_locked_track_bends_nothing(cx: &mut TestAppContext) {
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    let mut s = auto_chart(cx, fader, SegmentShapeRow::Straight, (0.2, 0.8));
    s.update_model(|d| {
        d.edit(EditCommand::Lane {
            edit: vizdaw_ffi::edit::LaneEdit::SetLocked {
                seq: 3,
                lanes: vec![30],
                locked: true,
            },
        });
    });
    let curve = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.strip_chart(PANE_SLOT).drawn_curve(0))
            .unwrap()
    };
    let straight = curve(&mut s);
    let edits = s.fake.edits().len();
    let sets = s.model(|d| d.status_sets());
    let from = s.at_tick(Q / 2);
    // A click bends nothing, so it says nothing.
    s.drag(from, from, option());
    assert_eq!(s.model(|d| d.status_sets()), sets);
    s.down(from, option());
    for i in 1..6 {
        s.move_to(point(from.x, from.y - px(6. * i as f32)), option());
        assert_eq!(curve(&mut s), straight);
    }
    s.up(point(from.x, from.y - px(30.)), option());
    assert_eq!(s.fake.edits().len(), edits, "{:?}", s.fake.edits());
    assert_eq!(s.model(|d| d.status_sets()), sets + 1);
    let said = s.model(|d| d.status().map(str::to_owned)).unwrap();
    assert!(said.ends_with(" is locked. Nothing was changed."), "{said}");
}

/// A lock that lands while a bend is held ends it at once, with one
/// message.
#[gpui::test]
fn a_lock_during_a_bend_ends_it(cx: &mut TestAppContext) {
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    let mut s = auto_chart(cx, fader, SegmentShapeRow::Straight, (0.2, 0.8));
    let curve = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.strip_chart(PANE_SLOT).drawn_curve(0))
            .unwrap()
    };
    let straight = curve(&mut s);
    let from = s.at_tick(Q / 2);
    s.down(from, option());
    s.move_to(point(from.x, from.y - px(20.)), option());
    assert_ne!(curve(&mut s), straight);
    let sets = s.model(|d| d.status_sets());
    let lock = |s: &mut Setup, locked| {
        s.update_model(|d| {
            d.edit(EditCommand::Lane {
                edit: vizdaw_ffi::edit::LaneEdit::SetLocked {
                    seq: 3,
                    lanes: vec![30],
                    locked,
                },
            });
        })
    };
    lock(&mut s, true);
    assert_eq!(curve(&mut s), straight);
    assert_eq!(s.model(|d| d.status_sets()), sets + 1);
    lock(&mut s, false);
    let edits = s.fake.edits().len();
    let to = point(from.x, from.y - px(30.));
    s.move_to(to, option());
    assert_eq!(curve(&mut s), straight);
    s.up(to, option());
    assert_eq!(s.fake.edits().len(), edits, "{:?}", s.fake.edits());
    assert_eq!(s.model(|d| d.status_sets()), sets + 1);
}

/// A row that holds its value (mute) cannot curve: no edit, and no stroke.
#[gpui::test]
fn an_option_drag_on_a_mute_row_does_nothing(cx: &mut TestAppContext) {
    let mute = AutomationTargetRow::StripMute { strip: 1 };
    let mut s = auto_chart(cx, mute, SegmentShapeRow::Hold, (0., 1.));
    s.fake.clear_calls();
    let from = s.at_tick(Q / 2);
    s.drag(from, point(from.x, from.y - px(20.)), option());
    assert!(s.fake.edits().is_empty());
    assert!(s.model(|d| !d.gesture_open()));
}

/// A pattern is not among the events: the strip chart says where it is changed.
#[gpui::test]
fn the_strip_chart_says_a_pattern_is_left_out(cx: &mut TestAppContext) {
    use vizdaw_app::pattern_hits::PATTERNS_NOT_LISTED;
    let f = roll_fake();
    let rows = vec![vizdaw_app::testing::beat_row(5, 0, 1)];
    f.set_events(3, 31, rows);
    let mut s = setup(cx, f);
    let on = |lane| EditorTarget::Lane { seq: 3, lane };
    s.update_model(|d| d.open_detail(on(31), Some(DetailEditorKind::StripChart)));
    assert!(s.find("text", PATTERNS_NOT_LISTED).is_some());
    s.update_model(|d| d.open_detail(on(32), Some(DetailEditorKind::StripChart)));
    assert!(s.find("text", PATTERNS_NOT_LISTED).is_none());
}
