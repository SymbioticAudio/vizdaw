//! The track header's routing row and its output and destination pickers
//! (with the destination's MPE Output sections), and the input picker's
//! MPE Input section (slice 10h Task 5; README 234, 251, 252). The pickers
//! read the session once, when they open (Ruling 5, Review Focus 5), and
//! act on the document of the window that drew them (Review Focus 4).
//! Driven through GPUI's test platform with the scripted session's
//! `routing_fake()`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, WindowHandle};
use vizdaw_app::testing::{FakeSession, dest_row, routing_fake};
use vizdaw_app::{DocId, DocumentModel, DocumentStore};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneInputRow};
use vizdaw_ffi::mpe::{MpeRow, MpeZoneRow};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

/// One demo window: its session and the window.
struct Win {
    fake: Arc<FakeSession>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

struct Setup {
    app: Entity<AppState>,
    wins: Vec<Win>,
}

/// The app with one demo window per fake, in order, no calls logged yet.
fn setup(cx: &mut TestAppContext, fakes: Vec<FakeSession>) -> Setup {
    let fakes: Vec<Arc<FakeSession>> = fakes.into_iter().map(Arc::new).collect();
    let queue = Mutex::new(fakes.iter().cloned().collect::<VecDeque<_>>());
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || {
            let f = queue.lock().unwrap().pop_front().expect("a fake left");
            Ok(f as Arc<dyn vizdaw_app::session::DocSession>)
        }),
        Box::new(|_| Ok(Arc::new(routing_fake()))),
    );
    let app = cx.update(|cx| vizdaw_gpui::install(store, cx));
    let mut wins = Vec::new();
    for fake in fakes {
        let window = cx.update(|cx| vizdaw_gpui::new_demo(cx).expect("a demo window"));
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        fake.clear_calls();
        wins.push(Win {
            fake,
            window,
            cx: vcx,
        });
    }
    Setup { app, wins }
}

impl Win {
    fn doc(&self) -> DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn model<R>(&mut self, app: &Entity<AppState>, f: impl FnOnce(&DocumentModel) -> R) -> R {
        let doc = self.doc();
        app.read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn update_model(&mut self, app: &Entity<AppState>, f: impl FnOnce(&mut DocumentModel)) {
        let doc = self.doc();
        app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// The model reads the session's tracks again.
    fn relanes(&mut self, app: &Entity<AppState>) {
        let mut n = self.fake.snap();
        n.version += 1;
        self.update_model(app, |d| d.apply(n));
    }

    fn status(&mut self, app: &Entity<AppState>) -> Option<String> {
        self.model(app, |d| d.status().map(String::from))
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

    /// The open menus' items: (title, enabled, checked).
    fn items(&mut self) -> Vec<(String, bool, bool)> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| (e.label, e.enabled, e.selected))
            .collect()
    }

    fn titles(&mut self) -> Vec<String> {
        self.items().into_iter().map(|i| i.0).collect()
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn activate(&mut self) {
        self.window
            .update(&mut self.cx, |_, window, _| window.activate_window())
            .unwrap();
        self.cx.run_until_parked();
    }

    /// The track whose routing picker is open.
    fn routing_picker(&mut self) -> Option<u64> {
        self.window
            .read_with(&self.cx, |v, _| v.track_headers().routing_picker())
            .unwrap()
    }

    fn lane_edits(&self) -> Vec<LaneEdit> {
        self.fake
            .edits()
            .into_iter()
            .filter_map(|e| match e {
                EditCommand::Lane { edit } => Some(edit),
                _ => None,
            })
            .collect()
    }

    fn output_reads(&self) -> usize {
        self.fake
            .calls()
            .iter()
            .filter(|c| *c == "output_paths")
            .count()
    }

    /// Three redraws with nothing else happening.
    fn refresh_three_times(&mut self) {
        for _ in 0..3 {
            self.cx.update(|_, cx| cx.refresh_windows());
            self.cx.run_until_parked();
        }
    }
}

const LOWER: MpeRow = MpeRow {
    zone: MpeZoneRow::Lower,
    members: 15,
    bend_range: 48,
};

/// README 234: an audio track's routing row names its output, a MIDI
/// track's its destination (Swift `E/LaneHeaderView.swift:219-224`).
#[gpui::test]
fn the_routing_row_names_the_output_or_destination(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![routing_fake()]);
    let w = &mut s.wins[0];
    assert_eq!(
        w.element("menu", "Output of Chords").value.as_deref(),
        Some("\u{2192} Audio 1")
    );
    assert_eq!(
        w.element("menu", "Destination of Groove").value.as_deref(),
        Some("\u{25BE} Piano")
    );
    assert!(w.find("menu", "Destination of Chords").is_none());
    assert!(w.find("menu", "Output of Groove").is_none());
}

/// The output picker: "No Output", then the paths, the track's checked; a
/// pick is one Set Track Output and the status names the path.
#[gpui::test]
fn the_output_picker_sets_the_output(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![routing_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    assert_eq!(w.routing_picker(), None);
    w.click("menu", "Output of Chords");
    assert_eq!(w.routing_picker(), Some(31));
    // The press selected the track too, as the input row's does.
    assert_eq!(w.model(&app, DocumentModel::selected_lanes), [31]);
    assert_eq!(
        w.items(),
        [
            ("No Output".into(), true, false),
            ("Audio 1".into(), true, true),
            ("Audio 2".into(), true, false),
        ]
    );
    // Under the routing row.
    let row = w.element("menu", "Output of Chords").bounds;
    let first = w.element("menuitem", "No Output").bounds;
    assert!(first.origin.y >= row.bottom(), "{first:?} under {row:?}");
    w.click("menuitem", "Audio 2");
    assert_eq!(w.routing_picker(), None);
    assert_eq!(
        w.lane_edits(),
        [LaneEdit::SetOutput {
            seq: 3,
            lane: 31,
            output: Some(6)
        }]
    );
    assert_eq!(w.status(&app).as_deref(), Some("Audio 2"));
    assert!(w.find("menuitem", "No Output").is_none());
}

/// README 252's menu half: the destination picker sets the destination;
/// on a track playing a destination it holds that destination's MPE
/// Output sections, whose choices set the destination's MPE.
#[gpui::test]
fn the_destination_picker_sets_the_destination_and_its_mpe(cx: &mut TestAppContext) {
    let f = routing_fake();
    f.set_destinations(vec![
        dest_row(5, "Piano"),
        dest_row(6, "Bass Synth"),
        dest_row(7, "Fake Synth"),
    ]);
    let mut s = setup(cx, vec![f]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.click("menu", "Destination of Groove");
    assert_eq!(w.routing_picker(), Some(30));
    let titles = w.titles();
    assert_eq!(
        titles[..4],
        ["No Destination", "Piano", "Bass Synth", "Fake Synth"],
        "{titles:?}"
    );
    w.click("menuitem", "No Destination");
    assert_eq!(w.routing_picker(), None);
    assert_eq!(
        w.lane_edits(),
        [LaneEdit::SetDest {
            seq: 3,
            lane: 30,
            dest: None
        }]
    );
    // Groove now plays Fake Synth (7).
    let mut lanes = w.fake.lanes_of(3);
    lanes[0].midi_dest = Some(7);
    lanes[0].destination = Some("Fake Synth".into());
    w.fake.set_lanes(3, lanes);
    w.relanes(&app);
    w.click("menu", "Destination of Groove");
    let items = w.items();
    let title = items
        .iter()
        .position(|i| i.0 == "MPE Output: Fake Synth")
        .unwrap_or_else(|| panic!("no MPE Output title in {items:?}"));
    assert!(!items[title].1, "the title is disabled");
    assert_eq!(
        items[title + 1..],
        [
            ("Off".into(), true, true),
            ("Lower Zone".into(), true, false),
            ("Upper Zone".into(), true, false),
        ]
    );
    w.fake.clear_calls();
    w.click("menuitem", "Lower Zone");
    assert_eq!(w.routing_picker(), None);
    assert!(
        w.fake
            .calls()
            .contains(&"set_destination_mpe(7,Some(Lower,15,48))".to_owned()),
        "{:?}",
        w.fake.calls()
    );
}

/// README 251: a MIDI-input track's input picker ends with the titled
/// "MPE Input" section (Off checked); a choice is one Set Track MPE; with
/// MPE on, the picker also offers the members and the bend range.
#[gpui::test]
fn the_input_picker_has_mpe_input(cx: &mut TestAppContext) {
    let f = routing_fake();
    let mut lanes = f.lanes_of(3);
    lanes[0].input = Some(LaneInputRow::Midi {
        port: None,
        channel: None,
    });
    f.set_lanes(3, lanes);
    let mut s = setup(cx, vec![f]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.click("menu", "Input of Groove");
    let items = w.items();
    let n = items.len();
    assert_eq!(
        items[n - 4..],
        [
            ("MPE Input".into(), false, false),
            ("Off".into(), true, true),
            ("Lower Zone".into(), true, false),
            ("Upper Zone".into(), true, false),
        ],
        "{items:?}"
    );
    w.click("menuitem", "Lower Zone");
    assert_eq!(
        w.lane_edits(),
        [LaneEdit::SetMpe {
            seq: 3,
            lane: 30,
            mpe: Some(LOWER)
        }]
    );
    w.relanes(&app);
    w.click("menu", "Input of Groove");
    let titles = w.titles();
    assert!(titles.contains(&"Member Channels".to_owned()), "{titles:?}");
    assert!(
        titles.contains(&"Pitch Bend Range".to_owned()),
        "{titles:?}"
    );
    assert!(w.item_checked("Lower Zone"));
}

impl Win {
    fn item_checked(&mut self, title: &str) -> bool {
        let items = self.items();
        items
            .iter()
            .find(|i| i.0 == title)
            .unwrap_or_else(|| panic!("no item {title:?} in {items:?}"))
            .2
    }
}

/// Review Focus 5: an open picker draws from the rows read when it
/// opened; redraws read nothing more.
#[gpui::test]
fn the_pickers_read_the_session_once(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![routing_fake()]);
    let w = &mut s.wins[0];
    w.click("menu", "Output of Chords");
    w.cx.run_until_parked();
    assert_eq!(w.output_reads(), 1, "{:?}", w.fake.calls());
    w.refresh_three_times();
    assert_eq!(w.output_reads(), 1, "{:?}", w.fake.calls());
    assert!(w.find("menuitem", "Audio 2").is_some(), "still open");
    w.cx.simulate_keystrokes("escape");
    w.cx.run_until_parked();
    assert_eq!(w.routing_picker(), None);

    let before = w.fake.destination_reads();
    w.click("menu", "Destination of Groove");
    w.cx.run_until_parked();
    let opened = w.fake.destination_reads();
    assert_eq!(opened, before + 1);
    w.refresh_three_times();
    assert_eq!(w.fake.destination_reads(), opened);
    assert!(w.find("menuitem", "Bass Synth").is_some(), "still open");
}

/// Review Focus 5: a busy read is a disabled item in the menu, and no
/// alert.
#[gpui::test]
fn a_busy_read_says_so_in_the_menu(cx: &mut TestAppContext) {
    let busy = || VizError::Busy {
        message: "editor opening".into(),
    };
    let f = routing_fake();
    f.set_output_paths_error(Some(busy()));
    f.set_call_error("destinations", Some(busy()));
    let mut s = setup(cx, vec![f]);
    let w = &mut s.wins[0];
    w.click("menu", "Output of Chords");
    assert_eq!(
        w.items(),
        [
            ("No Output".into(), true, false),
            ("Outputs unavailable (busy)".into(), false, false),
        ]
    );
    let alert =
        w.cx.update(|_, cx| AppState::global(cx).read(cx).store.alert().cloned());
    assert!(alert.is_none(), "{alert:?}");
    w.cx.simulate_keystrokes("escape");
    w.cx.run_until_parked();
    w.click("menu", "Destination of Groove");
    assert_eq!(
        w.items(),
        [
            ("No Destination".into(), true, false),
            ("Destinations unavailable (busy)".into(), false, false),
        ]
    );
    let alert =
        w.cx.update(|_, cx| AppState::global(cx).read(cx).store.alert().cloned());
    assert!(alert.is_none(), "{alert:?}");
}

/// Review Focus 4: window A's output picker acts on A's document, even
/// with window B key.
#[gpui::test]
fn the_routing_pickers_act_on_their_own_document(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![routing_fake(), routing_fake()]);
    s.wins[0].activate();
    s.wins[0].click("menu", "Output of Chords");
    s.wins[1].activate();
    s.wins[0].click("menuitem", "Audio 2");
    assert_eq!(
        s.wins[0].lane_edits(),
        [LaneEdit::SetOutput {
            seq: 3,
            lane: 31,
            output: Some(6)
        }]
    );
    assert!(s.wins[1].fake.edits().is_empty());
    assert_eq!(s.wins[1].output_reads(), 0);
}
