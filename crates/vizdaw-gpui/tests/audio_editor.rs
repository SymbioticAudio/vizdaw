//! The Audio Editor in the bottom pane (Swift `S/AudioEditorPane.swift`,
//! slice 10f Task 6): Editors › Audio Editor (⌘5), the empty state, the
//! bar and its boxes, the shape pickers, Normalize and the zoom, in the
//! Arrange and the Mix view, driven through GPUI's test platform with the
//! scripted session.

use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, TestAppContext,
    VisualTestContext, WindowHandle,
};
use vizdaw_app::audio_editor::{AudioBox, AudioEditorEntry, EMPTY_MESSAGE, REGION_BUSY};
use vizdaw_app::editor::{PaneSide, PaneView};
use vizdaw_app::testing::{AudioFakeOptions, FakeSession, audio_fake, audio_fake_with, demo_fake};
use vizdaw_app::{DocumentStore, commands};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{AudioEdit, EditCommand};
use vizdaw_ffi::events::{FadeRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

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
        s.labels("button"),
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
        s.labels("button")[..2],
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
