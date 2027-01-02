//! Automation lanes in the arrange window, the views (Task 11): the
//! Automation button in a track's header, the lane headers (value picker,
//! automation mode, close and add), the lane rows drawn level with their
//! headers, and the Pencil, the Option bend and the shape menu on a lane,
//! driven through GPUI's test platform with the scripted session.

use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
    point, px,
};
use serde_json::json;
use vizdaw_app::DocumentStore;
use vizdaw_app::editor::Tool;
use vizdaw_app::strip_chart::v32;
use vizdaw_app::testing::{FakeSession, demo_fake, roll_fake, strip_row};
use vizdaw_app::theme::themes;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow as T, EventKindRow, EventRow, SegmentShapeRow as S,
};
use vizdaw_ffi::mixer::{BusRow, MixerSnapshot, StripKindRow};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

/// One bar of 4/4, in ticks: 160 points at the default zoom.
const BAR: i64 = 61_440;
const RULER: f32 = 22.;
const ROW: f32 = 48.;

const FADER: T = T::StripFader { strip: 1 };
const PAN: T = T::StripPan { strip: 1 };

const AUTOMATION: &str = "Automation of Chords";
const FADER_HEADER: &str = "Fader · Synth lane of Chords";
const FADER_ROW: &str = "Fader · Synth automation on Chords";
const PAN_HEADER: &str = "Pan · Synth lane of Chords";
const PAN_ROW: &str = "Pan · Synth automation on Chords";
const BASS: &str = "MIDI track, Bass, no destination";

struct Setup {
    fake: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

/// `roll_fake` (Song 3: Groove 30, Chords 31 and Bass 32, both on the
/// built-in synth) with a mixer: Synth (1), Bus 1 (2) and Master (0).
fn lanes_fake() -> FakeSession {
    let f = roll_fake();
    f.set_mixer(MixerSnapshot {
        version: 0,
        strips: vec![
            strip_row(1, "Synth", StripKindRow::BuiltinSynth),
            strip_row(2, "Bus 1", StripKindRow::Bus),
            strip_row(0, "Master", StripKindRow::Master),
        ],
        buses: vec![BusRow {
            id: 2,
            name: "Bus 1".into(),
        }],
        groups: vec![],
        vcas: vec![],
    });
    f
}

fn auto_row(id: u64, tick: i64, target: T, v: f64, shape: S) -> EventRow {
    EventRow {
        automation: Some(AutomationRow {
            target,
            value: v,
            shape,
        }),
        value: v32(v),
        duration: 0,
        ..EventRow::blank(id, tick, EventKindRow::Automation)
    }
}

/// Chords holds a fader ramp from bar 1 (0.2) to bar 2 (0.8).
fn with_ramp() -> FakeSession {
    let f = lanes_fake();
    f.set_events(
        3,
        31,
        vec![
            auto_row(50, 0, FADER, 0.2, S::Straight),
            auto_row(51, BAR, FADER, 0.8, S::Straight),
        ],
    );
    f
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
    // Exact ticks: no snap.
    s.update_model(|d| d.update_layout(|l| l.snap.enabled = false));
    s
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

    fn element(&mut self, role: &str, label: &str) -> Element {
        let all = self.elements();
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
    }

    fn canvas(&mut self) -> Element {
        self.element("group", "Arrangement")
    }

    /// A point `x` points into the canvas, `y` points below its top.
    fn at(&mut self, x: f32, y: f32) -> Point<Pixels> {
        let c = self.canvas().bounds.origin;
        point(c.x + px(x), c.y + px(y))
    }

    fn click_at(&mut self, at: Point<Pixels>, modifiers: Modifiers) {
        self.cx.simulate_click(at, modifiers);
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.click_at(at, Modifiers::none());
    }

    fn right_click_at(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>, modifiers: Modifiers) {
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, modifiers);
        self.cx.run_until_parked();
        let mid = point(from.x, (from.y + to.y) / 2.);
        self.cx
            .simulate_mouse_move(mid, Some(MouseButton::Left), modifiers);
        self.cx.run_until_parked();
        self.cx
            .simulate_mouse_move(to, Some(MouseButton::Left), modifiers);
        self.cx.run_until_parked();
        self.cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
        self.cx.run_until_parked();
    }

    fn lanes(&mut self) -> Vec<T> {
        self.model(|d| d.arrange_lanes(3, 31))
    }

    fn use_theme(&mut self, id: &str) {
        self.cx.update(|_, cx| {
            let state = AppState::global(cx);
            state.update(cx, |s, _| {
                let mut prefs = vizdaw_app::Prefs::in_memory();
                prefs.set_raw("appearance", json!({ "theme": id })).unwrap();
                s.set_prefs(prefs);
            });
        });
        self.cx.refresh().unwrap();
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn automation_button_opens_lane(cx: &mut TestAppContext) {
    let mut s = setup(cx, lanes_fake());
    assert_eq!(
        s.element("button", AUTOMATION).value.as_deref(),
        Some("off")
    );
    assert!(s.find("group", FADER_HEADER).is_none());
    s.click("button", AUTOMATION);
    // A track with no automation opens on its strip's fader.
    assert_eq!(s.lanes(), vec![FADER]);
    assert_eq!(s.element("button", AUTOMATION).value.as_deref(), Some("on"));
    assert!(s.find("group", FADER_HEADER).is_some());
    assert!(s.find("group", FADER_ROW).is_some());
    // The lane header has the value picker, the strip's mode, ✕ and +.
    assert_eq!(
        s.element("menu", "Value of Chords lane 1").value.as_deref(),
        Some("Fader · Synth")
    );
    assert_eq!(
        s.element("menu", "Automation Mode of Chords lane 1")
            .value
            .as_deref(),
        Some("Read")
    );
    assert!(s.find("button", "Close Chords lane 1").is_some());
    assert!(s.find("button", "Add Lane to Chords").is_some());
    // The mode is the strip's, shared with the mixer.
    s.click("menu", "Automation Mode of Chords lane 1");
    s.click("menuitem", "Touch");
    assert!(
        s.fake
            .calls()
            .iter()
            .any(|c| c.starts_with("set_automation_mode")),
        "{:?}",
        s.fake.calls()
    );
    // The button again closes the lanes; the events stay.
    s.click("button", AUTOMATION);
    assert!(s.lanes().is_empty());
    assert!(s.find("group", FADER_HEADER).is_none());
    assert!(s.find("group", FADER_ROW).is_none());
}

/// A VCA's fader and the master's are in the picker of any track; the
/// lane's mode is then the VCA's (four modes) or the master's.
#[gpui::test]
fn lanes_show_vcas_and_the_master(cx: &mut TestAppContext) {
    let f = lanes_fake();
    let mut mixer = vizdaw_app::session::DocSession::mixer(&f).unwrap();
    mixer.vcas = vec![vizdaw_app::testing::vca_row(7, "Drums", &[1], 0.)];
    f.set_mixer(mixer);
    let mut s = setup(cx, f);
    s.click("button", AUTOMATION);
    s.click("menu", "Value of Chords lane 1");
    s.click("menuitem", "VCAs");
    s.click("menuitem", "VCA Drums Fader");
    assert_eq!(s.lanes(), vec![T::VcaFader { vca: 7 }]);
    assert!(s.find("group", "VCA Drums Fader lane of Chords").is_some());
    s.click("menu", "Automation Mode of Chords lane 1");
    assert!(s.find("menuitem", "Write").is_none(), "a VCA has no Write");
    s.click("menuitem", "Touch");
    let calls = s.fake.calls();
    assert!(
        !calls.iter().any(|c| c.starts_with("set_automation_mode")),
        "not the track's strip: {calls:?}"
    );
    let sent = format!("{:?}", s.fake.run_mixers());
    assert!(
        sent.contains("mixer.set_vca") && sent.contains("\"touch\""),
        "{sent}"
    );

    s.click("menu", "Value of Chords lane 1");
    s.click("menuitem", "Master");
    s.click("menuitem", "Fader");
    assert_eq!(s.lanes(), vec![T::StripFader { strip: 0 }]);
    s.click("menu", "Automation Mode of Chords lane 1");
    s.click("menuitem", "Write");
    let calls = s.fake.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("set_automation_mode") && c.contains("[0]")),
        "the master's: {calls:?}"
    );
}

#[gpui::test]
fn velocity_scale_lane_has_no_mode_button(cx: &mut TestAppContext) {
    // Bass on an external destination: no strip, Velocity Scale only.
    let f = lanes_fake();
    f.set_destinations(vec![
        vizdaw_app::testing::dest_row(5, "Piano"),
        vizdaw_app::testing::ext_dest(6, "Bass Synth", Default::default()),
    ]);
    let mut s = setup(cx, f);
    s.click("button", "Automation of Bass");
    assert_eq!(
        s.model(|d| d.arrange_lanes(3, 32)),
        vec![T::VelocityScale { dest: 6 }]
    );
    assert!(s.find("menu", "Value of Bass lane 1").is_some());
    assert!(s.find("menu", "Automation Mode of Bass lane 1").is_none());
}

#[gpui::test]
fn lane_header_picker_changes_target(cx: &mut TestAppContext) {
    let mut s = setup(cx, lanes_fake());
    s.click("button", AUTOMATION);
    s.click("menu", "Value of Chords lane 1");
    // The strip's controls are a submenu named for the strip.
    s.click("menuitem", "Synth");
    assert!(
        s.element("menuitem", "Fader").selected,
        "the lane's target is checked"
    );
    s.click("menuitem", "Pan");
    assert_eq!(s.lanes(), vec![PAN]);
    assert!(s.find("group", PAN_HEADER).is_some());
    assert!(s.find("group", PAN_ROW).is_some());
    assert!(s.find("menuitem", "Pan").is_none(), "the menu closed");
}

#[gpui::test]
fn lane_close_hides_lane(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_ramp());
    s.click("button", AUTOMATION);
    s.click("button", "Add Lane to Chords");
    assert_eq!(s.lanes(), vec![FADER, PAN]);
    s.click("button", "Close Chords lane 1");
    assert_eq!(s.lanes(), vec![PAN]);
    assert!(s.find("group", FADER_HEADER).is_none());
    assert!(s.find("group", FADER_ROW).is_none());
    assert!(s.find("group", PAN_HEADER).is_some());
    // Its events stay.
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
}

#[gpui::test]
fn pencil_in_lane_adds_point(cx: &mut TestAppContext) {
    let mut s = setup(cx, lanes_fake());
    s.click("button", AUTOMATION);
    s.update_model(|d| d.set_tool(Tool::Pencil));
    let detail = s.model(|d| d.detail_target());
    // The lane is row 2 (Groove, Chords, the lane); bar 2, mid height.
    let at = s.at(160., RULER + 2. * ROW + ROW / 2.);
    s.click_at(at, Modifiers::none());
    let Some(EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }) = s.fake.edits().last().cloned()
    else {
        panic!("expected an insert, got {:?}", s.fake.edits());
    };
    assert_eq!((seq, lane), (3, 31));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tick, BAR);
    let a = events[0].automation.unwrap();
    assert_eq!(a.target, FADER);
    assert!((a.value - 0.5).abs() < 0.01, "{}", a.value);
    // No piano roll opened for the lane's track.
    assert_eq!(s.model(|d| d.detail_target()), detail);
}

#[gpui::test]
fn right_click_lane_segment_opens_shape_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_ramp());
    s.click("button", AUTOMATION);
    // Half way along the ramp.
    let at = s.at(80., RULER + 2. * ROW + ROW / 2.);
    s.right_click_at(at);
    for item in ["Straight", "Ease In", "Ease Out", "S-Curve", "Hold"] {
        assert!(s.find("menuitem", item).is_some(), "no {item}");
    }
    assert!(s.element("menuitem", "Straight").selected);
    s.click("menuitem", "Ease In");
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::SetShape {
                events: vec![50],
                shape: S::EaseIn { bend: 500 },
            }
        })
    );
    assert!(s.find("menuitem", "Ease In").is_none(), "the menu closed");
    // Past the last point there is no segment: no menu.
    let after = s.at(400., RULER + 2. * ROW + ROW / 2.);
    s.right_click_at(after);
    assert!(s.find("menuitem", "Ease In").is_none());
}

#[gpui::test]
fn option_drag_on_lane_bends_and_moves_no_block(cx: &mut TestAppContext) {
    let f = with_ramp();
    f.set_blocks(3, 31, vec![vizdaw_app::testing::block_row(0, BAR, &[1, 2])]);
    let mut s = setup(cx, f);
    s.click("button", AUTOMATION);
    // The ramp at x 80 is half way: 0.5, the lane's middle.
    let y = RULER + 2. * ROW + ROW / 2.;
    let from = s.at(80., y);
    let to = s.at(80., y - 10.);
    let opt = Modifiers {
        alt: true,
        ..Modifiers::none()
    };
    s.drag(from, to, opt);
    let edits = s.fake.edits();
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert!(
        matches!(
            &edits[0],
            EditCommand::Event {
                edit: EventEdit::SetShape { events, shape: S::EaseOut { .. } }
            } if events == &vec![50]
        ),
        "{edits:?}"
    );
    assert!(s.model(|d| d.gesture().is_none()), "no block drag opened");
}

#[gpui::test]
fn track_headers_stay_aligned_with_lane_rows(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_ramp());
    s.click("button", AUTOMATION);
    s.click("button", "Add Lane to Chords");
    assert_eq!(s.lanes(), vec![FADER, PAN]);
    let canvas = s.canvas().bounds;
    for (header, row, i) in [(FADER_HEADER, FADER_ROW, 2.), (PAN_HEADER, PAN_ROW, 3.)] {
        let h = s.element("group", header).bounds;
        let r = s.element("group", row).bounds;
        assert_eq!(h.origin.y, r.origin.y, "{header}");
        assert_eq!(r.origin.y, canvas.origin.y + px(RULER + i * ROW), "{row}");
    }
    // The track below the lanes is level with its canvas row too.
    let bass = s.element("button", BASS).bounds;
    assert_eq!(bass.origin.y, canvas.origin.y + px(RULER + 4. * ROW));
}

/// The lower edge of a lane's header sets how tall the lane is; the canvas
/// row and every row under it stay level with the headers.
#[gpui::test]
fn dragging_a_lane_headers_edge_sets_its_height(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_ramp());
    s.click("button", AUTOMATION);
    s.click("button", "Add Lane to Chords");
    let grip = format!("{FADER_HEADER} Height");
    let from = s.element("slider", &grip).bounds.center();
    s.drag(from, point(from.x, from.y + px(52.)), Modifiers::none());
    assert_eq!(s.model(|d| d.arrange_lane_height(3, 31, 0)), 100.);
    let top = s.canvas().bounds.origin.y + px(RULER);
    for (header, row, y, h) in [
        (FADER_HEADER, FADER_ROW, 96., 100.),
        (PAN_HEADER, PAN_ROW, 196., 48.),
    ] {
        let header = s.element("group", header).bounds;
        let row = s.element("group", row).bounds;
        assert_eq!((header.origin.y, row.origin.y), (top + px(y), top + px(y)));
        // A header is recorded inside its 1-point separator.
        assert_eq!(
            (header.size.height + px(1.), row.size.height),
            (px(h), px(h))
        );
    }
    assert_eq!(s.element("button", BASS).bounds.origin.y, top + px(244.));

    // Let go: the pointer no longer moves it.
    s.cx.simulate_mouse_move(point(from.x, from.y), None, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.model(|d| d.arrange_lane_height(3, 31, 0)), 100.);

    // The point at bar 2, at 0.8, is found where the taller lane draws it.
    let at = s.at(160., RULER + 96. + 4. + 0.2 * (100. - 8.));
    s.click_at(at, Modifiers::none());
    assert_eq!(
        s.model(|d| d.lane_selection().iter().copied().collect::<Vec<_>>()),
        [51]
    );

    // A double click on the edge: the usual height.
    let at = s.element("slider", &grip).bounds.center();
    for click_count in [1, 2] {
        s.cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        s.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    }
    s.cx.run_until_parked();
    assert_eq!(s.model(|d| d.arrange_lane_height(3, 31, 0)), 48.);
    assert!(s.fake.edits().is_empty(), "no edit, no undo step");
}

#[gpui::test]
fn lanes_paint_in_every_theme(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_ramp());
    s.click("button", AUTOMATION);
    s.click("button", "Add Lane to Chords");
    // A selected point (bar 2, at 0.8), so every kind of mark is drawn.
    let at = s.at(160., RULER + 2. * ROW + 4. + 0.2 * (ROW - 8.));
    s.click_at(at, Modifiers::none());
    assert_eq!(s.model(|d| d.lane_selection().len()), 1);
    let ids: Vec<&str> = themes().iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids.len(), 6, "{ids:?}");
    for id in ids {
        s.use_theme(id);
        assert!(s.find("group", FADER_ROW).is_some(), "{id}");
        assert!(s.find("group", PAN_ROW).is_some(), "{id}");
    }
}

/// Delete with a point picked takes the point: a region selected before it
/// stays.
#[gpui::test]
fn delete_takes_the_picked_point_not_the_region(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_ramp());
    s.click("button", AUTOMATION);
    s.update_model(|d| {
        d.set_selection(vizdaw_ffi::selection::SelectionRow {
            time_range: None,
            lanes: vec![vizdaw_ffi::edit::LaneRef { seq: 3, lane: 32 }],
            events: vec![1],
        });
    });
    // The point at bar 2, at 0.8.
    let at = s.at(160., RULER + 2. * ROW + 4. + 0.2 * (ROW - 8.));
    s.click_at(at, Modifiers::none());
    s.cx.simulate_keystrokes("backspace");
    s.cx.run_until_parked();
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![51] }
        })
    );
}

const TEMPO_BAND: f32 = 64.;

#[gpui::test]
fn ruler_menu_toggles_tempo_lane(cx: &mut TestAppContext) {
    use vizdaw_gpui::arrangement::{
        HIDE_TEMPO_LANE, INSERT_TEMPO_CHANGE, SHOW_TEMPO_LANE, TEMPO_LANE,
    };
    let mut s = setup(cx, lanes_fake());
    assert!(s.find("group", TEMPO_LANE).is_none(), "hidden at first");
    let ruler = s.at(100., 8.);
    s.right_click_at(ruler);
    assert!(
        s.find("menuitem", INSERT_TEMPO_CHANGE).is_some(),
        "it stays"
    );
    assert!(s.find("menuitem", HIDE_TEMPO_LANE).is_none());
    s.click("menuitem", SHOW_TEMPO_LANE);
    assert!(s.model(|d| d.tempo_lane_shown()));
    assert!(
        s.find("menuitem", SHOW_TEMPO_LANE).is_none(),
        "the menu closed"
    );
    // The band sits under the ruler, and the rows move down by it.
    let canvas = s.canvas().bounds;
    let band = s.element("group", TEMPO_LANE).bounds;
    assert_eq!(band.origin.y, canvas.origin.y + px(RULER));
    assert_eq!(band.size.height, px(TEMPO_BAND));
    let bass = s.element("button", BASS).bounds;
    assert_eq!(
        bass.origin.y,
        canvas.origin.y + px(RULER + TEMPO_BAND + 2. * ROW)
    );
    // Hidden again from the same menu.
    s.right_click_at(ruler);
    assert!(s.find("menuitem", SHOW_TEMPO_LANE).is_none());
    s.click("menuitem", HIDE_TEMPO_LANE);
    assert!(!s.model(|d| d.tempo_lane_shown()));
    assert!(s.find("group", TEMPO_LANE).is_none());
    let bass = s.element("button", BASS).bounds;
    assert_eq!(bass.origin.y, canvas.origin.y + px(RULER + 2. * ROW));
}

#[gpui::test]
fn track_headers_stay_aligned_with_tempo_lane_shown(cx: &mut TestAppContext) {
    use vizdaw_gpui::arrangement::TEMPO_LANE;
    use vizdaw_gpui::track_headers::TEMPO_LANE_HEADER;
    let mut s = setup(cx, with_ramp());
    s.update_model(|d| d.set_tempo_lane_shown(true));
    s.click("button", AUTOMATION);
    s.click("button", "Add Lane to Chords");
    assert_eq!(s.lanes(), vec![FADER, PAN]);
    let canvas = s.canvas().bounds;
    let top = canvas.origin.y + px(RULER + TEMPO_BAND);
    // The tempo lane's header is level with its band.
    let header = s.element("group", TEMPO_LANE_HEADER).bounds;
    let band = s.element("group", TEMPO_LANE).bounds;
    assert_eq!(header.origin.y, band.origin.y);
    for (header, row, i) in [(FADER_HEADER, FADER_ROW, 2.), (PAN_HEADER, PAN_ROW, 3.)] {
        let h = s.element("group", header).bounds;
        let r = s.element("group", row).bounds;
        assert_eq!(h.origin.y, r.origin.y, "{header}");
        assert_eq!(r.origin.y, top + px(i * ROW), "{row}");
    }
    let bass = s.element("button", BASS).bounds;
    assert_eq!(bass.origin.y, top + px(4. * ROW));
}

#[gpui::test]
fn pencil_in_tempo_lane_sets_tempo_not_a_track(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::SequenceEdit;
    let mut s = setup(cx, lanes_fake());
    s.update_model(|d| {
        d.set_tempo_lane_shown(true);
        d.set_tool(Tool::Pencil);
    });
    let detail = s.model(|d| d.detail_target());
    // Bar 2, in the band's middle (120 BPM: the range is 115 to 125).
    let at = s.at(160., RULER + TEMPO_BAND / 2.);
    s.click_at(at, Modifiers::none());
    let Some(EditCommand::Sequence {
        edit: SequenceEdit::SetTempo { seq, tempo },
    }) = s.fake.edits().last().cloned()
    else {
        panic!("expected a SetTempo, got {:?}", s.fake.edits());
    };
    assert_eq!(seq, 3);
    assert_eq!(tempo.len(), 2, "{tempo:?}");
    assert_eq!(tempo[1].tick, BAR);
    assert_eq!(tempo[1].shape, S::Hold, "after the last point it holds");
    assert!((tempo[1].bpm - 120.).abs() < 0.5, "{}", tempo[1].bpm);
    // No track was touched: no piano roll opened.
    assert_eq!(s.model(|d| d.detail_target()), detail);
    // A right click on the tempo segment opens its shape menu.
    let seg = s.at(80., RULER + TEMPO_BAND / 2.);
    s.right_click_at(seg);
    s.click("menuitem", "Ease In");
    let Some(EditCommand::Sequence {
        edit: SequenceEdit::SetTempo { tempo, .. },
    }) = s.fake.edits().last().cloned()
    else {
        panic!("expected a SetTempo");
    };
    assert_eq!(tempo[0].shape, S::EaseIn { bend: 500 });
}

#[gpui::test]
fn tempo_lane_paints_in_every_theme(cx: &mut TestAppContext) {
    use vizdaw_gpui::arrangement::TEMPO_LANE;
    let mut s = setup(cx, with_ramp());
    s.update_model(|d| d.set_tempo_lane_shown(true));
    for t in themes() {
        s.use_theme(&t.id);
        assert!(s.find("group", TEMPO_LANE).is_some(), "{}", t.id);
    }
}

/// Spec §8 C1: a Co-Producer track's row is washed in the accent, recorded
/// before its blocks (so painted under them); its automation lane carries
/// the edge only; another track's row carries neither; Make Mine (the flag
/// off) clears both.
#[gpui::test]
fn a_co_producer_lane_paints_the_wash_under_its_blocks(cx: &mut TestAppContext) {
    use vizdaw_gpui::co_producer_badge::{EDGE_LABEL, EDGE_WIDTH};
    use vizdaw_gpui::co_producer_mark::WASH_LABEL;
    let f = with_ramp();
    f.set_blocks(
        3,
        31,
        vec![BlockRow {
            start: 0,
            end: BAR,
            kind: BlockKind::Events,
            events: vec![1],
            label: None,
            ref_seq: None,
            muted: false,
            region: None,
            loops: 1,
            name: None,
            pattern: false,
        }],
    );
    let mut s = setup(cx, f);
    let reread = |s: &mut Setup, version: u64| {
        let mut n = s.fake.snap();
        n.version += version;
        s.update_model(|d| d.apply(n));
    };
    // Nothing is marked on the canvas of a composer's track.
    let canvas = s.canvas();
    let mark = |s: &mut Setup, label: &str| -> Vec<(usize, Element)> {
        let canvas = s.canvas();
        s.elements()
            .into_iter()
            .enumerate()
            .filter(|(_, e)| {
                e.role == "image" && e.label == label && e.path.starts_with(&canvas.path)
            })
            .collect()
    };
    assert!(mark(&mut s, WASH_LABEL).is_empty() && mark(&mut s, EDGE_LABEL).is_empty());
    s.click("button", AUTOMATION);
    assert!(mark(&mut s, WASH_LABEL).is_empty() && mark(&mut s, EDGE_LABEL).is_empty());

    s.fake.set_co_producer(3, 31, true);
    reread(&mut s, 1);
    // The wash covers Chords' row (the second), and only that.
    let washes = mark(&mut s, WASH_LABEL);
    assert_eq!(washes.len(), 1, "{washes:#?}");
    let (wash_at, wash) = &washes[0];
    let top = canvas.bounds.origin.y + px(RULER + ROW);
    assert_eq!(wash.bounds.origin.y, top);
    assert_eq!(wash.bounds.origin.x, canvas.bounds.origin.x);
    assert_eq!(wash.bounds.size.height, px(ROW));
    assert_eq!(wash.bounds.size.width, canvas.bounds.size.width);
    // It precedes the row's block buttons in the tree (and so is painted
    // before them).
    let block = s
        .elements()
        .into_iter()
        .position(|e| e.role == "button" && e.label.starts_with("Block on Chords"))
        .expect("Chords' block");
    assert!(*wash_at < block, "wash {wash_at} after block {block}");
    // The track's edge, then its lane's: both 4 points wide, at the left,
    // the lane's on the lane's own row (the third), with no second wash.
    let edges = mark(&mut s, EDGE_LABEL);
    assert_eq!(edges.len(), 2, "{edges:#?}");
    assert!(edges[0].0 < block);
    assert_eq!(edges[0].1.bounds.origin.y, top);
    for (_, e) in &edges {
        assert_eq!(e.bounds.size.width, px(EDGE_WIDTH));
        assert_eq!(e.bounds.size.height, px(ROW));
        assert_eq!(e.bounds.origin.x, canvas.bounds.origin.x);
    }
    assert_eq!(edges[1].1.bounds.origin.y, top + px(ROW));
    // The lane header carries the edge too, with its content right of it.
    let header = s.element("group", FADER_HEADER);
    let header_edge: Vec<_> = s
        .elements()
        .into_iter()
        .filter(|e| {
            e.label == EDGE_LABEL && e.path.starts_with(&header.path) && e.path != header.path
        })
        .collect();
    assert_eq!(header_edge.len(), 1, "{header_edge:#?}");
    assert_eq!(header_edge[0].bounds.left(), header.bounds.left());
    let value = s.element("menu", "Value of Chords lane 1");
    assert!(value.bounds.left() >= header.bounds.left() + px(EDGE_WIDTH));

    // Make Mine clears the flag, and both marks go.
    s.fake.set_co_producer(3, 31, false);
    reread(&mut s, 2);
    assert!(mark(&mut s, WASH_LABEL).is_empty() && mark(&mut s, EDGE_LABEL).is_empty());
}

/// The lower edge of a track's header, and of the tempo lane's, sets how
/// tall it is; everything under it stays level with the canvas.
#[gpui::test]
fn dragging_a_track_or_tempo_headers_edge_sets_its_height(cx: &mut TestAppContext) {
    use vizdaw_gpui::arrangement::TEMPO_LANE;
    let mut s = setup(cx, with_ramp());
    s.update_model(|d| d.set_tempo_lane_shown(true));
    s.click("button", AUTOMATION);
    let pull = |s: &mut Setup, grip: &str, dy: f32| {
        let from = s.element("slider", grip).bounds.center();
        s.drag(from, point(from.x, from.y + px(dy)), Modifiers::none());
    };
    pull(&mut s, "Chords Height", 52.);
    pull(&mut s, "Tempo Height", 36.);
    assert_eq!(s.model(|d| d.track_row_height(3, 31)), 100.);
    assert_eq!(s.model(|d| d.arrange_top_band()), 100.);
    let top = s.canvas().bounds.origin.y + px(RULER);
    let band = s.element("group", TEMPO_LANE).bounds;
    assert_eq!((band.origin.y, band.size.height), (top, px(100.)));
    // Groove, the taller Chords, its lane, Bass.
    let y = |s: &mut Setup, role: &str, label: &str| s.element(role, label).bounds.origin.y - top;
    assert_eq!(y(&mut s, "group", FADER_HEADER), px(100. + 48. + 100.));
    assert_eq!(y(&mut s, "group", FADER_ROW), px(100. + 48. + 100.));
    assert_eq!(y(&mut s, "button", BASS), px(100. + 48. + 100. + 48.));

    // A double click on an edge: the usual height, and nothing selected.
    for grip in ["Chords Height", "Tempo Height"] {
        let at = s.element("slider", grip).bounds.center();
        for click_count in [1, 2] {
            s.cx.simulate_event(gpui::MouseDownEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count,
                first_mouse: false,
            });
            s.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        }
        s.cx.run_until_parked();
    }
    assert_eq!(s.model(|d| d.track_row_height(3, 31)), 48.);
    assert_eq!(s.model(|d| d.arrange_top_band()), 64.);
    assert!(s.model(|d| d.selection().lanes.is_empty()));
    assert!(s.fake.edits().is_empty(), "no edit, no undo step");
}

/// A lane's menu, open in the header of a track that hides, goes for good:
/// it is not back when the track shows again.
#[gpui::test]
fn a_lanes_menu_does_not_come_back(cx: &mut TestAppContext) {
    const LANE: &str = "Value of Chords lane 1";
    let mut s = setup(cx, lanes_fake());
    s.click("button", AUTOMATION);
    s.click("menu", LANE);
    let items = |s: &mut Setup| {
        let all = s.elements();
        all.iter().filter(|e| e.role == "menuitem").count()
    };
    assert!(items(&mut s) > 0);
    let hide = |s: &mut Setup, hidden: bool| {
        s.update_model(|d| {
            d.edit(EditCommand::Lane {
                edit: LaneEdit::SetHidden {
                    seq: 3,
                    lanes: vec![31],
                    hidden,
                },
            });
        })
    };
    hide(&mut s, true);
    assert!(s.find("menu", LANE).is_none(), "hidden");
    assert_eq!(items(&mut s), 0);
    hide(&mut s, false);
    assert!(s.find("menu", LANE).is_some(), "shown again");
    assert_eq!(items(&mut s), 0, "it stays closed");
}
