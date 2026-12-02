//! The left pane's Inspector (Swift `InspectorPane`, `S/PaneViews.swift:
//! 122-188`) through GPUI's test platform with the scripted session: the
//! grid of rows, the Region name box that becomes a field on a click, and
//! what the field does when the selection moves, in one window or two.

use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle};
use vizdaw_app::editor::PaneView;
use vizdaw_app::inspector::EMPTY_MESSAGE;
use vizdaw_app::testing::{
    AudioFakeOptions, FakeSession, audio_fake, audio_fake_with, dest_row, lane_row, mixer_fake,
};
use vizdaw_app::{DocSession, DocumentStore};
use vizdaw_ffi::edit::{AudioEdit, EditCommand, LaneRef};
use vizdaw_ffi::events::EventRow;
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::snapshot::PluginRefRow;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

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
        Box::new(|_| Ok(Arc::new(audio_fake()))),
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

/// The left pane showing the Inspector, region 71 of Groove selected.
fn inspecting(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    let mut s = setup(cx, fake);
    s.show_inspector();
    s.select(&[30], &[71]);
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

    fn show_inspector(&mut self) {
        self.update_model(|d| {
            d.update_layout(|l| {
                let left = &mut l.views.current_mut().left;
                left.view = PaneView::Inspector;
                left.shown = true;
            })
        });
    }

    fn select(&mut self, lanes: &[u64], events: &[u64]) {
        let (lanes, events) = (lanes.to_vec(), events.to_vec());
        self.update_model(move |d| {
            d.set_selection(SelectionRow {
                time_range: None,
                lanes: lanes
                    .into_iter()
                    .map(|lane| LaneRef { seq: 3, lane })
                    .collect(),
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

    fn value(&mut self, role: &str, label: &str) -> Option<String> {
        let all = self.elements();
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
            .value
    }

    fn click_box(&mut self) {
        let at = self
            .find("textfield", "Region name")
            .expect("the box")
            .bounds
            .center();
        self.cx.simulate_click(at, gpui::Modifiers::none());
        self.cx.run_until_parked();
    }

    fn renames(&self) -> Vec<EditCommand> {
        self.fake
            .edits()
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    EditCommand::Audio {
                        edit: AudioEdit::SetName { .. }
                    }
                )
            })
            .collect()
    }
}

fn set_name(event: u64, name: Option<&str>) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::SetName {
            event,
            name: name.map(str::to_owned),
        },
    }
}

#[gpui::test]
fn the_inspector_view_lists_the_followed_track_and_its_region(cx: &mut TestAppContext) {
    let mut s = inspecting(
        cx,
        audio_fake_with(AudioFakeOptions {
            fade_in: 4_800,
            ..Default::default()
        }),
    );
    assert_eq!(s.value("text", "Name").as_deref(), Some("Groove"));
    assert_eq!(s.value("text", "Gain").as_deref(), Some("0.0 dB"));
    assert_eq!(s.value("text", "Fade In").as_deref(), Some("100 ms"));
    assert_eq!(s.value("textfield", "Region name").as_deref(), Some("tone"));
}

#[gpui::test]
fn the_empty_inspector_says_so(cx: &mut TestAppContext) {
    let mut s = setup(cx, audio_fake());
    s.show_inspector();
    assert!(s.find("text", EMPTY_MESSAGE).is_some());
}

#[gpui::test]
fn the_strip_view_shows_the_inspector_when_the_track_has_no_strip(cx: &mut TestAppContext) {
    let f = mixer_fake();
    let mut plug = dest_row(7, "Plug");
    plug.plugin = Some(PluginRefRow {
        format: vizdaw_ffi::snapshot::PluginFormatTag::Clap,
        id: "x.plug".into(),
        name: "Plug".into(),
        vendor: "V".into(),
        version: "1".into(),
    });
    f.set_destinations(vec![plug]);
    let mut chords = lane_row(43, "Chords", false);
    chords.midi_dest = Some(7);
    f.set_lanes(3, vec![chords]);
    let mut s = setup(cx, f);
    // The mixer is read in the Mix view; the Arrange view's left pane then
    // follows the track.
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_mix"));
    s.cx.run_until_parked();
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_arrange"));
    s.cx.run_until_parked();
    s.select(&[43], &[]);
    assert_eq!(s.value("text", "Name").as_deref(), Some("Chords"));
}

#[gpui::test]
fn typing_a_region_name_renames_once(cx: &mut TestAppContext) {
    let mut s = inspecting(cx, audio_fake());
    s.click_box();
    s.cx.simulate_input("Lead");
    // The core takes the name when the edit reaches it: its next read of
    // the track has it.
    let mut rows = s.fake.lane_events(3, 30).unwrap().events;
    rows.iter_mut()
        .filter(|r: &&mut EventRow| r.id == 71)
        .for_each(|r| r.region_name = Some("Lead".into()));
    s.fake.set_events(3, 30, rows);
    s.cx.simulate_keystrokes("enter");
    assert_eq!(s.renames(), vec![set_name(71, Some("Lead"))]);
    // Escape: nothing sent, the name stays.
    s.click_box();
    s.cx.simulate_input("x");
    s.cx.simulate_keystrokes("escape");
    assert_eq!(s.renames().len(), 1);
    assert_eq!(s.value("textfield", "Region name").as_deref(), Some("Lead"));
    // A blank name clears it.
    s.click_box();
    s.cx.simulate_keystrokes("secondary-a");
    s.cx.simulate_input(" ");
    s.cx.simulate_keystrokes("enter");
    assert_eq!(s.renames().last(), Some(&set_name(71, None)));
}

#[gpui::test]
fn the_transport_keys_wait_while_the_name_is_typed(cx: &mut TestAppContext) {
    let mut s = inspecting(cx, audio_fake());
    s.click_box();
    assert!(!s.model(|d| d.transport_keys_enabled()));
    s.cx.simulate_keystrokes("enter");
    assert!(s.model(|d| d.transport_keys_enabled()));
}

#[gpui::test]
fn selecting_another_region_commits_the_typed_name_to_the_first(cx: &mut TestAppContext) {
    let mut s = inspecting(cx, audio_fake());
    s.click_box();
    s.cx.simulate_input("Lead");
    s.select(&[30], &[72]);
    let renames = s.renames();
    assert_eq!(renames, vec![set_name(71, Some("Lead"))], "{renames:?}");
}

#[gpui::test]
fn a_cleared_name_is_cleared_when_the_selection_moves(cx: &mut TestAppContext) {
    let f = audio_fake();
    let mut rows = f.lane_events(3, 30).unwrap().events;
    rows.iter_mut()
        .filter(|r: &&mut EventRow| r.id == 71)
        .for_each(|r| r.region_name = Some("tone".into()));
    f.set_events(3, 30, rows);
    let mut s = inspecting(cx, f);
    s.click_box();
    s.cx.simulate_keystrokes("secondary-a backspace");
    s.select(&[30], &[72]);
    assert_eq!(s.renames(), vec![set_name(71, None)]);
}

#[gpui::test]
fn a_name_typed_in_one_window_renames_in_its_own_document(cx: &mut TestAppContext) {
    let first = Arc::new(audio_fake());
    let second = Arc::new(audio_fake());
    let (a, b) = (first.clone(), second.clone());
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(a.clone())),
        Box::new(move |_| Ok(b.clone())),
    );
    let (app, w1, w2) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let w1 = vizdaw_gpui::new_demo(cx).expect("window one");
        let w2 = vizdaw_gpui::new_demo(cx).expect("window two");
        (app, w1, w2)
    });
    let _ = (&app, w2);
    let mut cx1 = VisualTestContext::from_window(w1.into(), cx);
    cx1.run_until_parked();
    let doc = w1.read_with(&cx1, |v, _| v.doc()).unwrap();
    app.update(&mut cx1, |a, cx| {
        a.store.with_document(doc, |d, _| {
            d.update_layout(|l| {
                let left = &mut l.views.current_mut().left;
                left.view = PaneView::Inspector;
                left.shown = true;
            });
            d.set_selection(SelectionRow {
                time_range: None,
                lanes: vec![LaneRef { seq: 3, lane: 30 }],
                events: vec![71],
            });
        });
        cx.notify();
    });
    cx1.run_until_parked();
    let at = w1
        .read_with(&cx1, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap()
        .into_iter()
        .find(|e| e.role == "textfield" && e.label == "Region name")
        .expect("the box")
        .bounds
        .center();
    cx1.simulate_click(at, gpui::Modifiers::none());
    cx1.run_until_parked();
    cx1.simulate_input("Lead");
    cx1.simulate_keystrokes("enter");
    let named = |f: &Arc<FakeSession>| {
        f.edits()
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    EditCommand::Audio {
                        edit: AudioEdit::SetName { .. }
                    }
                )
            })
            .count()
    };
    assert_eq!((named(&first), named(&second)), (1, 0));
}

#[gpui::test]
fn the_inspector_reads_nothing_per_frame(cx: &mut TestAppContext) {
    let mut s = inspecting(cx, audio_fake());
    s.cx.run_until_parked();
    let (media, events) = (s.fake.media_reads(), s.fake.event_reads());
    for _ in 0..10 {
        s.cx.refresh().ok();
        s.cx.run_until_parked();
    }
    assert_eq!(s.fake.media_reads(), media);
    assert_eq!(s.fake.event_reads(), events);
}
