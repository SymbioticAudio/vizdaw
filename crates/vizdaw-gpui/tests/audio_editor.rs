//! The Audio Editor in the bottom pane (Swift `S/AudioEditorPane.swift`,
//! slice 10f Task 6): Editors › Audio Editor (⌘5), the empty state, the
//! bar and its boxes, the shape pickers, Normalize and the zoom, in the
//! Arrange and the Mix view, driven through GPUI's test platform with the
//! scripted session.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::audio_editor::geometry::SCALE_WIDTH;
use vizdaw_app::audio_editor::{AudioBox, AudioEditorEntry, EMPTY_MESSAGE, FrameAxis, REGION_BUSY};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, PaneSide, PaneView};
use vizdaw_app::testing::{
    AudioFakeOptions, FakeSession, ScriptedWave, audio_fake, audio_fake_with, audio_media_row,
    demo_fake,
};
use vizdaw_app::{DocumentStore, commands};
use vizdaw_ffi::edit::{AudioEdit, EditCommand};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::{OfflineReasonRow, OverviewStateRow, VizError};
use vizdaw_gpui::audio_editor::MenuPick;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, CloseWindow, DocumentWindow, WindowKind};

const PANE: &str = "Audio Editor Pane";
const BOTTOM: &str = "Bottom Pane";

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

/// The editor shown (⌘5) on `fake`, with `events` selected.
fn editing(cx: &mut TestAppContext, fake: FakeSession, events: &[u64]) -> Setup {
    let mut s = setup(cx, fake);
    s.keys("secondary-5");
    s.select(events);
    s.fake.clear_calls();
    s
}

fn audio(edit: AudioEdit) -> EditCommand {
    EditCommand::Audio { edit }
}

fn busy(m: &str) -> VizError {
    VizError::Busy { message: m.into() }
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

    fn select(&mut self, events: &[u64]) {
        let events = events.to_vec();
        self.update_model(move |d| {
            d.set_selection(SelectionRow {
                time_range: None,
                lanes: vec![],
                events,
            })
        });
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

    /// The elements inside the Audio Editor's pane, in tree order.
    fn in_pane(&mut self) -> Vec<Element> {
        let Some(p) = self.find("group", PANE) else {
            return vec![];
        };
        self.elements()
            .into_iter()
            .filter(|e| e.path.len() > p.path.len() && e.path.starts_with(&p.path))
            .collect()
    }

    fn get(&mut self, role: &str, label: &str) -> Option<Element> {
        self.in_pane()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn control(&mut self, role: &str, label: &str) -> Element {
        self.get(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in the Audio Editor"))
    }

    fn labels(&mut self, role: &str) -> Vec<String> {
        self.in_pane()
            .into_iter()
            .filter(|e| e.role == role)
            .map(|e| e.label)
            .collect()
    }

    /// As [`labels`](Self::labels), outside the canvas (its handles).
    fn bar_labels(&mut self, role: &str) -> Vec<String> {
        let canvas = self.get("group", "Audio Editor").map(|c| c.path);
        self.in_pane()
            .into_iter()
            .filter(|e| e.role == role)
            .filter(|e| canvas.as_ref().is_none_or(|c| !e.path.starts_with(c)))
            .map(|e| e.label)
            .collect()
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

    /// Opens shape picker `picker` and picks `item`.
    fn pick(&mut self, picker: &str, item: &str) {
        self.click("button", picker);
        let e = self
            .find("menuitem", item)
            .unwrap_or_else(|| panic!("no menuitem {item:?} in {picker}"));
        self.click_at(e.bounds.center());
    }

    /// Clicks box `label`, types `text` and presses Return.
    fn type_into(&mut self, label: &str, text: &str) {
        self.click("textfield", label);
        assert!(self.control("textfield", label).focused, "{label} edits");
        self.cx.simulate_input(text);
        self.keys("enter");
    }

    fn status(&mut self) -> Option<String> {
        self.model(|d| d.status().map(String::from))
    }

    fn edits(&self) -> Vec<EditCommand> {
        self.fake.edits()
    }

    /// The next snapshot, with Groove's track at a new revision, taken in.
    fn next_snapshot(&mut self) {
        let mut snap = self.fake.snap();
        snap.version += 1;
        for r in &mut snap.lane_revs {
            if (r.seq, r.lane) == (3, 30) {
                r.rev = snap.version;
            }
        }
        self.fake.set_idle(Some(snap));
        self.update_model(|d| {
            d.idle();
        });
    }
}

#[gpui::test]
fn command_5_shows_the_audio_editor(cx: &mut TestAppContext) {
    let mut s = setup(cx, audio_fake());
    assert!(s.find("group", PANE).is_none());
    s.keys("secondary-5");
    let bottom = s.model(|d| d.layout().views.arrange.bottom);
    assert_eq!(bottom.view, PaneView::AudioEditor);
    assert!(bottom.shown);
    let pane = s.find("group", PANE).expect("the Audio Editor's pane");
    let frame = s.find("group", BOTTOM).expect("the bottom pane");
    assert!(pane.path.starts_with(&frame.path), "in the bottom pane");
    let picker = s.find("button", BOTTOM).expect("the bottom pane's picker");
    assert_eq!(picker.value.as_deref(), Some("Audio Editor"));
}

#[gpui::test]
fn the_empty_state_says_what_to_select(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[]);
    for events in [&[][..], &[71, 72], &[1]] {
        s.select(events);
        assert!(s.get("text", EMPTY_MESSAGE).is_some(), "{events:?}");
        assert!(s.get("text", "Audio Editor").is_some(), "{events:?}");
        assert!(s.labels("textfield").is_empty(), "{events:?}: no box");
    }
}

#[gpui::test]
fn the_bar_lists_its_controls(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    assert_eq!(
        s.labels("textfield"),
        [
            "Region Gain",
            "Fade In Length",
            "Fade Out Length",
            "Region Start",
            "Region Length",
            "Normalize Peak"
        ]
    );
    assert_eq!(
        s.bar_labels("button"),
        [
            "Fade In Shape",
            "Fade Out Shape",
            "Normalize",
            "Zoom Out",
            "Zoom In",
            "Fit Region",
            "Shorter Waveform",
            "Taller Waveform"
        ]
    );
    // No pan control (plan 7c Ruling 11).
    let pan: Vec<String> = s
        .in_pane()
        .into_iter()
        .map(|e| e.label)
        .filter(|l| l.split_whitespace().any(|w| w == "Pan"))
        .collect();
    assert!(pan.is_empty(), "{pan:?}");
    // The titles are drawn, not tree items.
    assert!(s.get("text", "Gain").is_none());

    // A crossfaded region shows the Crossfade pair in the fade in's place.
    let mut s = editing(
        cx,
        audio_fake_with(AudioFakeOptions {
            overlap: Some(30_000),
            ..Default::default()
        }),
        &[71],
    );
    assert_eq!(
        s.labels("textfield")[..3],
        ["Region Gain", "Crossfade Length", "Fade Out Length"]
    );
    assert_eq!(
        s.bar_labels("button")[..2],
        ["Crossfade Shape", "Fade Out Shape"]
    );
    assert!(s.get("textfield", "Fade In Length").is_none());
    assert!(s.get("button", "Fade In Shape").is_none());
}

#[gpui::test]
fn typing_the_gain_commits_one_edit(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    assert_eq!(
        s.control("textfield", "Region Gain").value.as_deref(),
        Some("0.0 dB")
    );
    s.type_into("Region Gain", "-4.2");
    assert_eq!(
        s.edits().last(),
        Some(&audio(AudioEdit::SetGain {
            event: 71,
            gain_db: -4.2,
        }))
    );
    let n = s.edits().len();
    s.type_into("Region Gain", "abc");
    assert_eq!(s.edits().len(), n, "a refusal sends nothing");
    assert_eq!(s.status().as_deref(), Some(AudioEditorEntry::GAIN_HINT));
    assert!(!s.control("textfield", "Region Gain").focused, "it reverts");
}

/// Final review, Minor 1: a box being typed in when the shown region
/// changes ends without a commit, gives back the keys, and a later Return
/// sends nothing to either region.
#[gpui::test]
fn a_box_edit_does_not_follow_a_region_change(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    s.click("textfield", "Region Gain");
    assert!(s.control("textfield", "Region Gain").focused, "it edits");
    s.cx.simulate_input("-6");
    assert!(!s.model(|d| d.transport_keys_enabled()), "a box types");
    s.select(&[72]);
    let field = s.control("textfield", "Region Gain");
    assert!(!field.focused, "the edit ended");
    assert_eq!(field.value.as_deref(), Some("0.0 dB"), "72's gain shows");
    assert!(
        s.model(|d| d.transport_keys_enabled()),
        "the keys came back"
    );
    s.keys("enter");
    assert!(s.edits().is_empty(), "{:?}", s.edits());
}
/// Carried from Task 3's review: a commit refused because the region is
/// still being read keeps the typed text and the keyboard, so Return
/// tries again.
#[gpui::test]
fn a_busy_refusal_keeps_the_typed_text(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    s.fake.set_call_error("lane_events", Some(busy("busy")));
    s.next_snapshot();
    s.type_into("Region Gain", "-3");
    assert!(s.edits().is_empty());
    assert_eq!(s.status().as_deref(), Some(REGION_BUSY));
    let field = s.control("textfield", "Region Gain");
    assert!(field.focused, "still typing");
    assert_eq!(field.value.as_deref(), Some("-3"), "the typed text stays");
    // The core answers: Return again commits it.
    s.fake.set_call_error("lane_events", None);
    s.keys("enter");
    assert_eq!(
        s.edits(),
        [audio(AudioEdit::SetGain {
            event: 71,
            gain_db: -3.,
        })]
    );
    assert!(!s.control("textfield", "Region Gain").focused);
}

#[gpui::test]
fn a_shape_picked_keeps_the_length(cx: &mut TestAppContext) {
    let fake = audio_fake_with(AudioFakeOptions {
        fade_out: 12_000,
        ..Default::default()
    });
    let mut s = editing(cx, fake, &[71]);
    assert_eq!(
        s.control("button", "Fade Out Shape").value.as_deref(),
        Some("Linear")
    );
    s.pick("Fade Out Shape", "S-Curve");
    assert_eq!(
        s.edits(),
        [audio(AudioEdit::SetFades {
            event: 71,
            fade_in: FadeRow {
                length: 0,
                shape: FadeShapeRow::Linear,
            },
            fade_out: FadeRow {
                length: 12_000,
                shape: FadeShapeRow::SCurve,
            },
        })]
    );
    assert!(s.find("menuitem", "S-Curve").is_none(), "the menu closed");
}

/// Carried from Task 5's review: a pick that arrives after the edited
/// region changed sends nothing.
#[gpui::test]
fn a_late_shape_pick_sends_nothing(cx: &mut TestAppContext) {
    let fake = audio_fake_with(AudioFakeOptions {
        fade_out: 12_000,
        ..Default::default()
    });
    let mut s = editing(cx, fake, &[71]);
    s.click("button", "Fade Out Shape");
    let item = s.find("menuitem", "S-Curve").expect("the shape menu");
    // The selection moves on before the window draws again.
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, _| {
        a.store.with_document(doc, |d, _| {
            d.set_selection(SelectionRow {
                time_range: None,
                lanes: vec![],
                events: vec![72],
            })
        });
    });
    s.click_at(item.bounds.center());
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    // Drawn again on 72, the menu is closed.
    s.update_model(|_| {});
    assert!(s.find("menuitem", "S-Curve").is_none());
    // A pick drawn for 71 that lands now, on 72, sends nothing; one drawn
    // for 72 is sent.
    let pick = |s: &mut Setup, event: u64| {
        s.window
            .update(&mut s.cx, |w, _, cx| {
                w.audio_pick_shape(event, AudioBox::FadeOut, FadeShapeRow::SCurve, cx)
            })
            .unwrap();
        s.cx.run_until_parked();
    };
    pick(&mut s, 71);
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    pick(&mut s, 72);
    assert_eq!(
        s.edits(),
        [audio(AudioEdit::SetFades {
            event: 72,
            fade_in: FadeRow {
                length: 0,
                shape: FadeShapeRow::Linear,
            },
            fade_out: FadeRow {
                length: 0,
                shape: FadeShapeRow::SCurve,
            },
        })]
    );
}

#[gpui::test]
fn normalize_from_the_bar_never_opens_a_dialog(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    s.type_into("Normalize Peak", "-1");
    s.click("button", "Normalize");
    assert_eq!(s.fake.normalizations(), vec![(vec![71], -1.0)]);
    assert!(s.model(|d| d.alert.is_none()), "no alert");
    let message = "The waveform of tone is still being built; try again in a moment.";
    s.fake.set_normalize_error(Some(busy(message)));
    s.click("button", "Normalize");
    assert_eq!(s.status().as_deref(), Some(message));
    assert!(s.model(|d| d.alert.is_none()), "no alert");
    assert_eq!(s.fake.normalizations().len(), 1);
}

#[gpui::test]
fn the_zoom_buttons_move_the_axis(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let fit = s.model(|d| d.audio_axis());
    assert!(s.model(|d| d.audio_width()) > 0., "the pane was measured");
    assert_eq!(s.model(|d| d.audio_shown_region()), Some(71));
    s.click("button", "Zoom In");
    assert_eq!(
        s.model(|d| d.audio_axis().frames_per_point),
        fit.frames_per_point / 2.
    );
    s.click("button", "Fit Region");
    assert_eq!(s.model(|d| d.audio_axis()), fit);
    s.click("button", "Taller Waveform");
    assert_eq!(s.model(|d| d.audio_amplitude()), 2);
    s.click("button", "Shorter Waveform");
    assert_eq!(s.model(|d| d.audio_amplitude()), 1);
    s.click("button", "Zoom Out");
    assert_eq!(
        s.model(|d| d.audio_axis().frames_per_point),
        fit.frames_per_point * 2.
    );
}

#[gpui::test]
fn a_steady_pane_writes_nothing(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let writes = s.model(|d| d.audio_editor_writes());
    for _ in 0..3 {
        s.update_model(|_| {});
    }
    assert_eq!(s.model(|d| d.audio_editor_writes()), writes);
}

#[gpui::test]
fn the_mix_view_lists_the_audio_editor_too(cx: &mut TestAppContext) {
    let mut s = setup(cx, audio_fake());
    s.select(&[71]);
    s.update_model(|d| {
        commands::perform_from_menu("ui.view_mix", d).unwrap();
        commands::run("ui.toggle_bottom", &[], d).unwrap();
    });
    assert!(s.model(|d| d.layout().views.mix.bottom.shown));
    let picker = s.find("button", BOTTOM).expect("the bottom pane's picker");
    s.click_at(picker.bounds.center());
    assert!(s.find("menuitem", "Audio Editor").is_some());
    let item = s.find("menuitem", "Audio Editor").unwrap();
    s.click_at(item.bounds.center());
    assert_eq!(
        s.model(|d| d.layout().views.mix.pane(PaneSide::Bottom).view),
        PaneView::AudioEditor
    );
    assert!(s.find("group", PANE).is_some());
    assert_eq!(
        s.control("textfield", "Region Gain").value.as_deref(),
        Some("0.0 dB")
    );
    assert_eq!(
        s.control("textfield", "Region Length").value.as_deref(),
        Some("0:01.000")
    );
    assert_eq!(s.model(|d| d.audio_shown_region()), Some(71));
}

// ---------------------------------------------------------------------
// The canvas (Task 7)

const CANVAS: &str = "Audio Editor";
const HANDLES: [&str; 5] = [
    "Fade In Handle",
    "Fade Out Handle",
    "Start Handle",
    "End Handle",
    "Gain Handle",
];

fn secondary_mods() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    }
}

impl Setup {
    fn canvas(&mut self) -> Element {
        self.control("group", CANVAS)
    }

    /// The canvas's children, in tree order.
    fn canvas_items(&mut self) -> Vec<Element> {
        let Some(c) = self.get("group", CANVAS) else {
            return vec![];
        };
        self.elements()
            .into_iter()
            .filter(|e| e.path.len() > c.path.len() && e.path.starts_with(&c.path))
            .collect()
    }

    fn handle(&mut self, label: &str) -> Element {
        self.canvas_items()
            .into_iter()
            .find(|e| e.label == label)
            .unwrap_or_else(|| panic!("no {label:?} on the canvas"))
    }

    fn down_with(&mut self, at: gpui::Point<Pixels>, m: Modifiers) {
        self.cx.simulate_mouse_down(at, MouseButton::Left, m);
        self.cx.run_until_parked();
    }

    fn down(&mut self, at: gpui::Point<Pixels>) {
        self.down_with(at, Modifiers::none());
    }

    fn move_to(&mut self, at: gpui::Point<Pixels>) {
        self.cx
            .simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn up(&mut self, at: gpui::Point<Pixels>) {
        self.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn right_click_at(&mut self, position: gpui::Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Right,
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Right,
            click_count: 1,
        });
        self.cx.run_until_parked();
    }

    fn wheel(&mut self, at: gpui::Point<Pixels>, dx: f32, dy: f32, m: Modifiers) {
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Lines(point(dx, dy)),
            modifiers: m,
            ..ScrollEvent::default()
        });
        self.cx.run_until_parked();
    }

    /// The session's edit calls (reads left out).
    fn edit_calls(&self) -> Vec<String> {
        self.fake
            .calls()
            .into_iter()
            .filter(|c| c.contains("edit"))
            .collect()
    }

    fn last_edit_call(&self) -> Option<String> {
        self.edit_calls().last().cloned()
    }

    fn no_gesture(&mut self) -> bool {
        self.model(|d| d.gesture().is_none())
    }

    /// A gain drag held 20 points up from the Gain Handle's centre, its
    /// gesture open; answers where the pointer is.
    fn mid_drag(&mut self) -> gpui::Point<Pixels> {
        let from = self.handle("Gain Handle").bounds.center();
        self.down(from);
        let to = point(from.x, from.y - px(20.));
        self.move_to(point(from.x, from.y - px(10.)));
        self.move_to(to);
        assert!(!self.no_gesture(), "the gesture opened");
        to
    }

    /// After a drag was cancelled: no undo step, no gesture open, and
    /// the release sends nothing.
    fn assert_cancelled(&mut self, to: gpui::Point<Pixels>) {
        assert_eq!(self.last_edit_call().as_deref(), Some("abort_edit"));
        assert!(!self.edit_calls().iter().any(|c| c == "end_edit"));
        assert!(self.no_gesture());
        let n = self.fake.calls().len();
        self.up(to);
        assert_eq!(self.fake.calls().len(), n, "the release sends nothing");
    }

    fn view<R>(&mut self, f: impl FnOnce(&DocumentWindow) -> R) -> R {
        self.window.read_with(&self.cx, |v, _| f(v)).unwrap()
    }
}

/// `T/AudioEditorViewTests.swift:38-61`.
#[gpui::test]
fn the_canvas_exposes_its_handles(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let canvas = s.canvas();
    let items = s.canvas_items();
    let labels: Vec<&str> = items.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(labels, HANDLES);
    for e in &items {
        let (b, c) = (e.bounds, canvas.bounds);
        assert!(
            b.origin.x >= c.origin.x
                && b.origin.y >= c.origin.y
                && b.origin.x + b.size.width <= c.origin.x + c.size.width
                && b.origin.y + b.size.height <= c.origin.y + c.size.height,
            "{} {b:?} inside {c:?}",
            e.label
        );
    }
    // Another region refits with no other call.
    s.select(&[72]);
    assert_eq!(s.model(|d| d.audio_shown_region()), Some(72));
    assert_eq!(s.canvas_items().len(), 5);
    s.select(&[]);
    assert!(s.canvas_items().is_empty());
}

/// README 219.
#[gpui::test]
fn a_gain_drag_is_one_undo_step(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let to = s.mid_drag();
    s.up(to);
    let calls = s.edit_calls();
    assert_eq!(
        calls
            .iter()
            .filter(|c| *c == "begin_edit(Region Gain)")
            .count(),
        1,
        "{calls:?}"
    );
    assert_eq!(calls.iter().filter(|c| *c == "end_edit").count(), 1);
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&audio(AudioEdit::SetGain {
            event: 71,
            gain_db: 5.0,
        }))
    );
    assert!(s.no_gesture());
}

/// README 219.
#[gpui::test]
fn escape_cancels_the_drag(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let from = s.handle("Fade In Handle").bounds.center();
    s.down(from);
    let to = point(from.x + px(20.), from.y);
    s.move_to(to);
    assert!(!s.no_gesture());
    s.keys("escape");
    let aborts = s.edit_calls().iter().filter(|c| *c == "abort_edit").count();
    assert_eq!(aborts, 1);
    s.assert_cancelled(to);
}

/// Review Focus 1.
#[gpui::test]
fn a_drag_ends_when_the_window_loses_focus(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let to = s.mid_drag();
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    s.assert_cancelled(to);
}

/// Review Focus 1: ⌘1, ⌃2 to Mix, and the bottom pane hidden.
#[gpui::test]
fn switching_the_pane_away_mid_drag_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let to = s.mid_drag();
    s.keys("secondary-1");
    s.assert_cancelled(to);

    let mut s = editing(cx, audio_fake(), &[71]);
    let to = s.mid_drag();
    s.update_model(|d| {
        commands::perform_from_menu("ui.view_mix", d).unwrap();
    });
    s.assert_cancelled(to);

    // Mix shows the Audio Editor too: the switch still ends the drag.
    let mut s = editing(cx, audio_fake(), &[71]);
    s.update_model(|d| {
        d.update_layout(|l| {
            l.views.mix.bottom.shown = true;
            l.views.mix.bottom.view = PaneView::AudioEditor;
        })
    });
    let to = s.mid_drag();
    s.update_model(|d| {
        commands::perform_from_menu("ui.view_mix", d).unwrap();
    });
    assert!(s.model(|d| d.audio_editor_showing()));
    s.assert_cancelled(to);

    let mut s = editing(cx, audio_fake(), &[71]);
    let to = s.mid_drag();
    s.update_model(|d| {
        commands::run("ui.toggle_bottom", &[], d).unwrap();
    });
    s.assert_cancelled(to);
}

#[gpui::test]
fn a_selection_change_mid_drag_ends_it(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let to = s.mid_drag();
    s.select(&[72]);
    s.assert_cancelled(to);
}

#[gpui::test]
fn closing_the_window_mid_drag_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    s.mid_drag();
    s.cx.dispatch_action(CloseWindow);
    s.cx.run_until_parked();
    s.cx.cx.update(|_| {});
    // The window and its document are gone: no gesture can be read, so
    // the session's calls stand in for "no gesture open".
    assert_eq!(s.last_edit_call().as_deref(), Some("abort_edit"));
    assert!(!s.edit_calls().iter().any(|c| c == "end_edit"));
}

/// The document closed from elsewhere (the control channel's file.close)
/// before its window's view lets go.
#[gpui::test]
fn closing_the_document_mid_drag_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    s.mid_drag();
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.close_document(doc);
        cx.notify();
    });
    s.cx.run_until_parked();
    assert_eq!(s.last_edit_call().as_deref(), Some("abort_edit"));
    assert!(!s.edit_calls().iter().any(|c| c == "end_edit"));
}

/// Review Focus 2 (Ruling 1): another window losing the keyboard ends
/// nothing of the pane's.
#[gpui::test]
fn an_editor_window_losing_focus_keeps_the_pane_drag(cx: &mut TestAppContext) {
    let mut s = setup(cx, audio_fake());
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 30 },
            Some(DetailEditorKind::PianoRoll),
        )
    });
    s.keys("secondary-alt-1");
    let editor = s.app.read_with(&s.cx, |a, _| {
        a.windows()
            .iter()
            .find_map(|w| match w.kind {
                WindowKind::Editor(_) => w.document_window(),
                _ => None,
            })
            .expect("a Piano Roll window")
    });
    s.keys("secondary-5");
    s.select(&[71]);
    s.fake.clear_calls();
    let to = s.mid_drag();
    let mut w = VisualTestContext::from_window(editor.into(), &s.cx);
    w.deactivate_window();
    w.run_until_parked();
    s.cx.run_until_parked();
    assert!(!s.no_gesture(), "the pane's drag is still open");
    assert!(!s.edit_calls().iter().any(|c| c == "abort_edit"));
    s.up(to);
    assert_eq!(s.last_edit_call().as_deref(), Some("end_edit"));
}

/// No pane leaks (10e Outcome 5): a second document's window keeps its
/// own region and axis.
#[gpui::test]
fn the_second_window_shows_its_own_region(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    // Another project, with its own session and nothing selected.
    let second = s
        .cx
        .update(|_, cx| vizdaw_gpui::open_path(std::path::Path::new("/tmp/x/Second.vizdaw"), cx))
        .expect("a second window");
    let mut w = VisualTestContext::from_window(second.into(), &s.cx);
    w.run_until_parked();
    let doc2 = second.read_with(&w, |v, _| v.doc()).unwrap();
    assert_ne!(doc2, s.doc());
    w.simulate_keystrokes("secondary-5");
    w.run_until_parked();
    let shown = |w: &mut VisualTestContext| {
        second
            .read_with(w, |v, _| {
                v.registry()
                    .borrow()
                    .elements()
                    .iter()
                    .any(|e| e.role == "text" && e.label == EMPTY_MESSAGE)
            })
            .unwrap()
    };
    assert!(shown(&mut w), "the second window shows the empty message");
    assert!(s.get("text", EMPTY_MESSAGE).is_none());
    assert_eq!(s.canvas_items().len(), 5, "the first shows region 71");
    let before = s
        .app
        .read_with(&s.cx, |a, _| a.store.document(doc2).unwrap().audio_axis());
    assert_eq!(before, FrameAxis::default());
    s.click("button", "Zoom In");
    let after = s
        .app
        .read_with(&s.cx, |a, _| a.store.document(doc2).unwrap().audio_axis());
    assert_eq!(after, FrameAxis::default(), "the second's axis is its own");
    assert!(shown(&mut w));
}

/// Review Focus 4: no per-frame writes, asks or defers.
#[gpui::test]
fn a_steady_pane_writes_and_asks_nothing(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    s.cx.run_until_parked();
    let writes = s.model(|d| d.audio_editor_writes());
    let asks = s.fake.overview_asks().len();
    let calls = s.fake.calls().len();
    let defers = s.view(|v| v.audio_editor().defers());
    assert!(!s.fake.envelope_asks().is_empty(), "the envelope was read");
    for _ in 0..3 {
        s.cx.refresh().unwrap();
        s.cx.run_until_parked();
    }
    assert_eq!(s.model(|d| d.audio_editor_writes()), writes);
    assert_eq!(s.fake.overview_asks().len(), asks);
    assert_eq!(s.fake.calls().len(), calls, "{:?}", s.fake.calls());
    assert_eq!(s.view(|v| v.audio_editor().defers()), defers);
}

/// Carried from Task 4: after a span change, until the new reply lands,
/// the old rows (another column count) stay drawn, stretched over the
/// new span, never indexed out of range.
#[gpui::test]
fn old_rows_stretch_until_the_new_reply_lands(cx: &mut TestAppContext) {
    let fake = audio_fake();
    fake.set_overview(
        5,
        ScriptedWave {
            state: OverviewStateRow::Ready,
            channels: 2,
            min: -0.5,
            max: 0.5,
        },
    );
    let mut s = editing(cx, fake, &[71]);
    let p = s.view(|v| v.audio_editor().painted()).expect("painted");
    assert_eq!(p.overview_columns, Some(p.span_columns));
    assert!(p.heard_bars > 0 && p.file_bars > 0);
    // The reads wait from now on.
    let stash: Rc<RefCell<Vec<vizdaw_app::store::SlowRead>>> = Rc::default();
    let into = stash.clone();
    s.app.update(&mut s.cx, |a, _| {
        a.store
            .set_spawner(Box::new(move |r| into.borrow_mut().push(r)))
    });
    s.click("button", "Zoom Out");
    assert!(!stash.borrow().is_empty(), "a read was asked");
    let p = s.view(|v| v.audio_editor().painted()).expect("painted");
    assert_ne!(p.overview_columns, Some(p.span_columns), "{p:?}");
    assert!(
        p.heard_bars > 0 && p.file_bars > 0,
        "the old rows stay drawn"
    );
    // The new reply lands.
    let reads = std::mem::take(&mut *stash.borrow_mut());
    s.app.update(&mut s.cx, |a, cx| {
        for r in reads {
            let landed = r.run();
            a.store.land(landed);
        }
        cx.notify();
    });
    s.cx.run_until_parked();
    let p = s.view(|v| v.audio_editor().painted()).expect("painted");
    assert_eq!(p.overview_columns, Some(p.span_columns));
}

/// README 220.
#[gpui::test]
fn the_shape_menu_sets_a_shape(cx: &mut TestAppContext) {
    let fake = audio_fake_with(AudioFakeOptions {
        fade_in: 12_000,
        ..Default::default()
    });
    let mut s = editing(cx, fake, &[71]);
    // Inside the fade in: right of the region's start, under the corner.
    let start = s.handle("Start Handle").bounds;
    let at = point(
        start.origin.x + start.size.width + px(6.),
        start.origin.y + start.size.height / 2.,
    );
    s.right_click_at(at);
    let item = s
        .find("menuitem", "Fade In: Linear")
        .expect("the shape menu");
    assert!(item.selected, "the current shape is checked");
    let pick = s.find("menuitem", "Fade In: S-Curve").unwrap();
    s.click_at(pick.bounds.center());
    assert_eq!(
        s.edits(),
        [audio(AudioEdit::SetFades {
            event: 71,
            fade_in: FadeRow {
                length: 12_000,
                shape: FadeShapeRow::SCurve,
            },
            fade_out: FadeRow {
                length: 0,
                shape: FadeShapeRow::Linear,
            },
        })]
    );
    assert!(s.find("menuitem", "Fade In: S-Curve").is_none(), "closed");
}

/// Carried from Task 6: a canvas menu pick drawn for one region sends
/// nothing once another shows.
#[gpui::test]
fn a_late_canvas_menu_pick_sends_nothing(cx: &mut TestAppContext) {
    let fake = audio_fake_with(AudioFakeOptions {
        fade_in: 12_000,
        ..Default::default()
    });
    let mut s = editing(cx, fake, &[71]);
    let start = s.handle("Start Handle").bounds;
    let at = point(
        start.origin.x + start.size.width + px(6.),
        start.origin.y + start.size.height / 2.,
    );
    s.right_click_at(at);
    let item = s.find("menuitem", "Fade In: S-Curve").expect("the menu");
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, _| {
        a.store.with_document(doc, |d, _| {
            d.set_selection(SelectionRow {
                time_range: None,
                lanes: vec![],
                events: vec![72],
            })
        });
    });
    s.click_at(item.bounds.center());
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    // The guard itself, with the menu drawn for 71 while 72 shows.
    let pick = s
        .window
        .update(&mut s.cx, |w, _, cx| {
            let pick = MenuPick::Shape(AudioBox::FadeIn, FadeShapeRow::SCurve);
            w.audio_pick_menu(71, pick, cx)
        })
        .unwrap();
    s.cx.run_until_parked();
    assert!(!pick);
    assert!(s.edits().is_empty(), "{:?}", s.edits());
}

/// README 218.
#[gpui::test]
fn command_scroll_zooms_and_a_plain_wheel_scrolls(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[71]);
    let c = s.canvas().bounds;
    let at = point(
        c.origin.x + px(SCALE_WIDTH) + (c.size.width - px(SCALE_WIDTH)) / 2.,
        c.origin.y + c.size.height / 2.,
    );
    let x = f32::from(at.x - c.origin.x) - SCALE_WIDTH;
    let before = s.model(|d| d.audio_axis());
    let under = before.frame_at(x);
    s.wheel(at, 0., 1., secondary_mods());
    let after = s.model(|d| d.audio_axis());
    assert!(
        after.frames_per_point < before.frames_per_point,
        "{before:?} → {after:?}"
    );
    assert!(
        (after.frame_at(x) - under).abs() <= after.frames_per_point,
        "the frame under the pointer stays"
    );
    s.wheel(at, 0., 1., Modifiers::none());
    let scrolled = s.model(|d| d.audio_axis());
    assert_eq!(scrolled.frames_per_point, after.frames_per_point);
    assert_ne!(scrolled.origin_frame, after.origin_frame);
}

/// README 222.
#[gpui::test]
fn an_offline_region_is_hatched_and_keeps_its_handles(cx: &mut TestAppContext) {
    let fake = audio_fake();
    let mut media = audio_media_row();
    media.offline = Some(OfflineReasonRow::Missing);
    fake.set_media(vec![media]);
    let mut s = setup(cx, fake);
    // The relink sheet asks first: the region stays offline.
    let leave = s.find("button", "Leave Offline").expect("the relink sheet");
    s.click_at(leave.bounds.center());
    s.keys("secondary-5");
    s.select(&[71]);
    let labels: Vec<String> = s
        .canvas_items()
        .into_iter()
        .filter(|e| e.role != "text")
        .map(|e| e.label)
        .collect();
    assert_eq!(labels, HANDLES);
    assert!(
        s.canvas_items()
            .iter()
            .any(|e| e.role == "text" && e.label == "Offline"),
        "the Offline pill"
    );
    let p = s.view(|v| v.audio_editor().painted()).expect("painted");
    assert!(p.hatched, "hatched");
    assert!(s.fake.overview_asks().is_empty(), "no overview is asked");
}

/// Region 71 of [`audio_fake`] with these fade lengths (linear), and 72
/// and 73 as they are.
fn regions_with_fades(fade_in: i64, fade_out: i64) -> Vec<EventRow> {
    let region = |id: u64, tick: i64, duration: i64, offset: u64, frames: u64| {
        let mut r = EventRow::blank(id, tick, EventKindRow::AudioRegion);
        r.duration = duration;
        r.media = Some(5);
        r.source_offset = offset;
        r.frames = frames;
        r
    };
    let mut r71 = region(71, 48_000, 61_440, 24_000, 48_000);
    r71.fade_in.length = fade_in;
    r71.fade_out.length = fade_out;
    vec![
        r71,
        region(72, 0, 30_720, 0, 24_000),
        region(73, 0, 30_720, 24_000, 24_000),
    ]
}

impl Setup {
    /// Opens the canvas menu inside region 71's 12 000-frame fade in.
    fn open_fade_in_menu(&mut self) {
        let start = self.handle("Start Handle").bounds;
        let at = point(
            start.origin.x + start.size.width + px(6.),
            start.origin.y + start.size.height / 2.,
        );
        self.right_click_at(at);
        assert!(
            self.find("menuitem", "Fade In: S-Curve").is_some(),
            "the menu"
        );
    }
}

/// Fix round 1 (review Important 1): a pick builds its edit from the row
/// shown at the pick, so an edit made while the menu was open (an undo,
/// a typed value) is never sent back.
#[gpui::test]
fn a_shape_pick_after_an_edit_keeps_the_current_lengths(cx: &mut TestAppContext) {
    let fake = audio_fake_with(AudioFakeOptions {
        fade_in: 12_000,
        ..Default::default()
    });
    let mut s = editing(cx, fake, &[71]);
    s.open_fade_in_menu();
    let item = s.find("menuitem", "Fade In: S-Curve").unwrap();
    // The fades change under the open menu (an undo, say).
    s.fake.set_events(3, 30, regions_with_fades(6_000, 3_000));
    s.next_snapshot();
    assert!(
        s.find("menuitem", "Fade In: S-Curve").is_some(),
        "still open"
    );
    s.click_at(item.bounds.center());
    assert_eq!(
        s.edits(),
        [audio(AudioEdit::SetFades {
            event: 71,
            fade_in: FadeRow {
                length: 6_000,
                shape: FadeShapeRow::SCurve,
            },
            fade_out: FadeRow {
                length: 3_000,
                shape: FadeShapeRow::Linear,
            },
        })]
    );
}

/// A pick while the region's read is not yet fresh is refused, as the
/// bar's is.
#[gpui::test]
fn a_shape_pick_while_busy_sends_nothing(cx: &mut TestAppContext) {
    let fake = audio_fake_with(AudioFakeOptions {
        fade_in: 12_000,
        ..Default::default()
    });
    let mut s = editing(cx, fake, &[71]);
    s.open_fade_in_menu();
    let item = s.find("menuitem", "Fade In: S-Curve").unwrap();
    s.fake.set_call_error("lane_events", Some(busy("busy")));
    s.next_snapshot();
    s.click_at(item.bounds.center());
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert_eq!(s.status().as_deref(), Some(REGION_BUSY));
}

/// Select All (⌘A) with the canvas holding the keyboard selects the
/// shown region; with none shown it does nothing.
#[gpui::test]
fn select_all_selects_the_region(cx: &mut TestAppContext) {
    let mut s = editing(cx, audio_fake(), &[72]);
    let c = s.canvas().bounds.center();
    s.click_at(c);
    s.model(|d| assert!(d.edited_region().is_some()));
    s.keys("secondary-a");
    let sel = s.model(|d| d.selection().clone());
    assert_eq!(sel.events, [72]);
    assert_eq!(sel.lanes.len(), 1, "{sel:?}");

    // Several events selected: no single region, nothing to select.
    s.select(&[71, 72]);
    let n = s
        .fake
        .calls()
        .iter()
        .filter(|c| *c == "set_selection")
        .count();
    s.keys("secondary-a");
    let after = s
        .fake
        .calls()
        .iter()
        .filter(|c| *c == "set_selection")
        .count();
    assert_eq!(n, after);
}
