//! The track header's menu (Takes ▸, Colour ▸, Make Mine), Takes ▸ in
//! the block menu, Make Mine in the strip name's menu and the Rename Take
//! sheet (slice 10h Task 4), each acting on the document of the window
//! that drew it (Review Focus 1 and 4). Driven through GPUI's test
//! platform with the scripted session's `takes_fake()`.

mod mixer_support;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::testing::{FakeSession, JobRequest, mixer_fake, takes_fake};
use vizdaw_app::{DocId, DocumentModel, DocumentStore};
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::{InPlaceCheckRow, InPlaceRequestRow};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow, RunCommand};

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
        Box::new(|_| Ok(Arc::new(takes_fake()))),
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

    fn item(&mut self, title: &str) -> (String, bool, bool) {
        let items = self.items();
        items
            .iter()
            .find(|i| i.0 == title)
            .cloned()
            .unwrap_or_else(|| panic!("no item {title:?} in {items:?}"))
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn right_press(&mut self, at: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        });
        self.cx.run_until_parked();
    }

    /// A right press on the header row of track `name`, in its empty
    /// space under the kind icon.
    fn right_press_row(&mut self, name: &str) {
        let row = self
            .elements()
            .into_iter()
            .find(|e| {
                e.role == "button"
                    && e.label
                        .split(", ")
                        .nth(1)
                        .is_some_and(|n| n.starts_with(name))
            })
            .unwrap_or_else(|| panic!("no header row {name}"));
        let at = point(row.bounds.origin.x + px(12.), row.bounds.origin.y + px(36.));
        self.right_press(at);
    }

    /// A right press on the block whose label starts `label`.
    fn right_press_block(&mut self, label: &str) {
        let block = self
            .elements()
            .into_iter()
            .find(|e| e.role == "button" && e.label.starts_with(label))
            .unwrap_or_else(|| panic!("no block {label}"));
        self.right_press(block.bounds.center());
    }

    /// The track whose header menu is open.
    fn header_menu(&mut self) -> Option<u64> {
        self.window
            .read_with(&self.cx, |v, _| v.track_headers().menu_lane())
            .unwrap()
    }

    fn sheet(&mut self) -> Option<String> {
        self.window
            .read_with(&self.cx, |v, _| v.sheet_label())
            .unwrap()
    }

    fn field(&mut self, label: &str) -> Option<String> {
        self.find("textfield", label).and_then(|e| e.value)
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn activate(&mut self) {
        self.window
            .update(&mut self.cx, |_, window, _| window.activate_window())
            .unwrap();
        self.cx.run_until_parked();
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

    /// Opens the header menu on `name` and its Takes ▸.
    fn open_takes(&mut self, name: &str) {
        self.right_press_row(name);
        self.click("menuitem", "Takes");
    }
}

const TS: &str = "Track Synth\u{2026}";
const EDIT: &str = "Edit Destination\u{2026}";
const NEW: &str = "New MIDI Destination\u{2026}";
const BOUNCE: &str = "Bounce in Place";
const RENAME_2: &str = "Rename \u{201C}Take 2\u{201D}\u{2026}";
const DELETE_2: &str = "Delete \u{201C}Take 2\u{201D}";

/// The header menu's titles: `middle` after Takes, then Bounce in Place,
/// Hide Track and Lock Track once they are offered, then `last`.
fn titles_with(middle: &[&str], last: &[&str]) -> Vec<String> {
    let flags: &[&str] = if core_control::track_flags::OFFERED {
        &["Hide Track", "Lock Track"]
    } else {
        &[]
    };
    let all = [&[TS, EDIT, NEW, "Takes"], middle, &[BOUNCE], flags, last].concat();
    all.into_iter().map(String::from).collect()
}

/// README 328: the header's menu is Takes ▸, a separator and Colour ▸;
/// Make Mine follows on a Co-Producer track. The selection stays.
#[gpui::test]
fn the_header_menu_lists_takes_colour_and_make_mine(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.update_model(&app, |d| d.select_track(31, false));
    assert_eq!(w.header_menu(), None);
    w.right_press_row("Groove");
    assert_eq!(w.header_menu(), Some(30));
    assert_eq!(w.titles(), titles_with(&["Colour"], &[]));
    w.click("menuitem", "Takes");
    // The tree records the open submenu's list after the menu's own rows;
    // Groove plays through no strip here, so Colour ▸ is disabled.
    let flags = ["Lock Track", "Hide Track"];
    let mut items = w.items();
    items.retain(|i| !flags.contains(&i.0.as_str()));
    assert_eq!(
        items,
        [
            (TS.into(), false, false),
            (EDIT.into(), false, false),
            (NEW.into(), true, false),
            ("Takes".into(), true, false),
            ("Colour".into(), false, false),
            (BOUNCE.into(), true, false),
            ("Take 1".into(), true, false),
            ("Take 2".into(), true, true),
            (RENAME_2.into(), true, false),
            (DELETE_2.into(), true, false),
        ]
    );
    assert_eq!(w.model(&app, DocumentModel::selected_lanes), [31]);
    w.keys("escape");
    assert_eq!(w.header_menu(), None);
    // Marked as Co-Producer's: a separator, then Make Mine.
    w.fake.set_co_producer(3, 30, true);
    w.relanes(&app);
    w.right_press_row("Groove");
    assert_eq!(w.titles(), titles_with(&["Colour"], &["Make Mine"]));
    w.click("menuitem", "Make Mine");
    assert_eq!(w.header_menu(), None);
    assert!(
        w.fake.calls().contains(&"make_mine_track(3,30)".to_owned()),
        "{:?}",
        w.fake.calls()
    );
    assert_eq!(w.model(&app, DocumentModel::selected_lanes), [31]);
}

/// Every bounce `w` was asked for.
fn bounces(w: &Win) -> Vec<InPlaceRequestRow> {
    let jobs = w.fake.jobs_started().into_iter();
    jobs.filter_map(|j| match j.request {
        JobRequest::BounceInPlace(r) => Some(r),
        _ => None,
    })
    .collect()
}

fn of_tracks(lanes: &[u64]) -> InPlaceRequestRow {
    InPlaceRequestRow {
        seq: 3,
        lanes: lanes.to_vec(),
        regions: vec![],
    }
}

/// Bounce in Place bounces the header's own track, or all the selected ones
/// when it is one of them.
#[gpui::test]
fn bounce_in_place_bounces_the_track_or_the_selection(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.update_model(&app, |d| d.select_track(31, false));
    w.right_press_row("Groove");
    w.click("menuitem", BOUNCE);
    assert_eq!(w.header_menu(), None);
    assert_eq!(bounces(w), [of_tracks(&[30])]);
    w.update_model(&app, |d| {
        while !d.jobs().is_empty() {
            d.poll_jobs();
        }
        d.select_track(30, false);
        d.select_track(31, true);
    });
    assert_eq!(w.model(&app, |d| d.selected_lanes().len()), 2);
    w.right_press_row("Groove");
    w.click("menuitem", BOUNCE);
    assert_eq!(bounces(w).last(), Some(&of_tracks(&[30, 31])));
}

const QUESTION: &str = "Reverb X is missing. Bounce Groove without it?";

fn missing(w: &Win) {
    w.fake.set_in_place_check(InPlaceCheckRow {
        question: Some(QUESTION.into()),
        ..Default::default()
    });
}

/// What is missing is asked about: Cancel starts nothing, Bounce goes on
/// without it.
#[gpui::test]
fn bounce_in_place_asks_about_what_is_missing(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    missing(w);
    w.right_press_row("Groove");
    w.click("menuitem", BOUNCE);
    assert_eq!(w.sheet().as_deref(), Some(BOUNCE));
    assert!(w.find("text", QUESTION).is_some());
    w.click("button", "Cancel");
    assert_eq!(w.sheet(), None);
    assert_eq!(bounces(w), []);
    // From the Track menu too.
    w.update_model(&app, |d| d.select_track(30, false));
    w.window
        .update(&mut w.cx, |v, window, cx| {
            v.run_command(&RunCommand::new("track.bounce_in_place"), window, cx)
        })
        .unwrap();
    w.cx.run_until_parked();
    assert_eq!(w.sheet().as_deref(), Some(BOUNCE));
    w.click("button", "Bounce");
    assert_eq!(w.sheet(), None);
    assert_eq!(bounces(w), [of_tracks(&[30])]);
    let yes = "bounce_in_place without_missing=true".to_owned();
    assert!(w.fake.calls().contains(&yes), "{:?}", w.fake.calls());
}

/// A track that cannot be bounced says why in the status line.
#[gpui::test]
fn bounce_in_place_says_why_not(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.fake.set_in_place_check(InPlaceCheckRow {
        refusal: Some("Groove is empty.".into()),
        ..Default::default()
    });
    w.right_press_row("Groove");
    w.click("menuitem", BOUNCE);
    assert_eq!(w.sheet(), None);
    let status = w.model(&app, |d| d.status().map(str::to_owned));
    assert_eq!(status.as_deref(), Some("Groove is empty."));
    assert_eq!(bounces(w), []);
}

/// README 328: Takes › Take 1 plays it, and the menu closes.
#[gpui::test]
fn choosing_a_take_plays_it(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let w = &mut s.wins[0];
    w.open_takes("Groove");
    w.click("menuitem", "Take 1");
    assert_eq!(
        w.lane_edits(),
        [LaneEdit::SetActiveTake {
            seq: 3,
            lane: 30,
            take: 300
        }]
    );
    assert_eq!(w.header_menu(), None);
    assert!(w.find("menuitem", "Take 1").is_none());
}

/// README 329: Rename… asks in a sheet holding the take's name; Return
/// renames, Esc sends nothing.
#[gpui::test]
fn rename_asks_in_a_sheet(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let w = &mut s.wins[0];
    w.open_takes("Groove");
    w.click("menuitem", RENAME_2);
    assert_eq!(w.header_menu(), None);
    assert_eq!(w.sheet().as_deref(), Some("Rename Take"));
    assert!(
        w.find("text", "A new name for \u{201C}Take 2\u{201D}:")
            .is_some()
    );
    assert_eq!(w.field("Take name").as_deref(), Some("Take 2"));
    // Esc: nothing.
    w.keys("escape");
    assert_eq!(w.sheet(), None);
    assert!(w.lane_edits().is_empty());
    w.open_takes("Groove");
    w.click("menuitem", RENAME_2);
    w.type_text("Chorus");
    w.keys("enter");
    assert_eq!(w.sheet(), None);
    assert_eq!(
        w.lane_edits(),
        [LaneEdit::RenameTake {
            seq: 3,
            lane: 30,
            take: 301,
            name: "Chorus".into()
        }]
    );
}

/// README 330: a track with one take cannot delete it.
#[gpui::test]
fn delete_is_disabled_with_one_take(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let w = &mut s.wins[0];
    w.open_takes("Chords");
    let delete = w.item("Delete \u{201C}Take 1\u{201D}");
    assert!(!delete.1, "{delete:?}");
    assert!(w.item("Rename \u{201C}Take 1\u{201D}\u{2026}").1);
}

/// README 329: the block menu has Takes ▸ above the separator before
/// Delete, and its items act as the header's do.
#[gpui::test]
fn the_block_menu_has_takes(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let w = &mut s.wins[0];
    w.right_press_block("Reference to Groove on Groove");
    // A reference's own items come first (slice 10m Task 4).
    let own = [
        "Open Sequence",
        "Parameters\u{2026}",
        "Make Private Copy",
        "Flatten",
        "Re-point To",
    ];
    let mut want: Vec<&str> = own.to_vec();
    want.extend(["Bounce in Place", "Takes", "Delete"]);
    assert_eq!(w.titles(), want);
    w.click("menuitem", "Takes");
    want.extend(["Take 1", "Take 2", RENAME_2, DELETE_2]);
    assert_eq!(w.titles(), want);
    w.click("menuitem", "Take 1");
    assert_eq!(
        w.lane_edits(),
        [LaneEdit::SetActiveTake {
            seq: 3,
            lane: 30,
            take: 300
        }]
    );
    assert!(w.find("menuitem", "Delete").is_none(), "it closes");
}

/// README 350: the strip name's menu has Make Mine after Rename…, on a
/// Co-Producer strip only.
#[gpui::test]
fn the_strip_menu_offers_make_mine(cx: &mut TestAppContext) {
    let f = mixer_fake();
    f.set_strip_co_producer(2, true);
    let mut s = mixer_support::setup(cx, f);
    s.right_click("text", "Master");
    assert!(!s.titles().contains(&"Make Mine".to_owned()));
    // Closed by a click outside it.
    s.click_at(point(px(2.), px(2.)));
    assert!(s.titles().is_empty());
    s.right_click("text", "Bus 1");
    let titles = s.titles();
    assert_eq!(titles[..2], ["Rename\u{2026}", "Make Mine"], "{titles:?}");
    s.click("menuitem", "Make Mine");
    assert!(
        s.fake.calls().contains(&"make_mine_strip(2)".to_owned()),
        "{:?}",
        s.fake.calls()
    );
}

/// Review Focus 4: A's header menu acts on A's document while B is key.
#[gpui::test]
fn the_header_menu_acts_on_its_own_windows_document(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake(), takes_fake()]);
    s.wins[1].activate();
    s.wins[0].open_takes("Groove");
    s.wins[0].click("menuitem", "Take 1");
    assert_eq!(
        s.wins[0].lane_edits(),
        [LaneEdit::SetActiveTake {
            seq: 3,
            lane: 30,
            take: 300
        }]
    );
    assert!(s.wins[1].fake.edits().is_empty());
}

/// Review Focus 4: the sheet renames in the window that opened it, even
/// with another window key.
#[gpui::test]
fn the_rename_sheet_keeps_its_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake(), takes_fake()]);
    s.wins[0].activate();
    s.wins[0].open_takes("Groove");
    s.wins[0].click("menuitem", RENAME_2);
    assert_eq!(s.wins[0].sheet().as_deref(), Some("Rename Take"));
    s.wins[1].activate();
    assert_eq!(s.wins[1].sheet(), None);
    s.wins[0].type_text("Chorus");
    s.wins[0].keys("enter");
    assert_eq!(
        s.wins[0].lane_edits(),
        [LaneEdit::RenameTake {
            seq: 3,
            lane: 30,
            take: 301,
            name: "Chorus".into()
        }]
    );
    assert!(s.wins[1].fake.edits().is_empty());
}

/// Review Focus 1: a sheet left open while its take goes refuses at OK;
/// and Rename… never opens a sheet for a take that is gone.
#[gpui::test]
fn the_rename_sheet_refuses_a_take_that_went(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.open_takes("Groove");
    w.click("menuitem", RENAME_2);
    assert_eq!(w.sheet().as_deref(), Some("Rename Take"));
    // Take 2 goes (an Undo elsewhere).
    let mut lanes = w.fake.lanes_of(3);
    lanes[0].takes.retain(|t| t.id == 300);
    lanes[0].active_take_id = 300;
    lanes[0].active_take = "Take 1".into();
    lanes[0].take_count = 1;
    w.fake.set_lanes(3, lanes);
    w.relanes(&app);
    w.keys("enter");
    assert_eq!(w.sheet(), None);
    assert!(w.fake.edits().is_empty(), "{:?}", w.fake.edits());
    assert_eq!(
        w.model(&app, |d| d.status().map(String::from)).as_deref(),
        Some("There is no take 301 on this track.")
    );
    // Asked for a take that is gone: no sheet, the status says so.
    w.update_model(&app, |d| d.set_status(None));
    w.window
        .update(&mut w.cx, |v, window, cx| {
            vizdaw_gpui::sheets::rename_take::show(v, 3, 30, 301, window, cx)
        })
        .unwrap();
    w.cx.run_until_parked();
    assert_eq!(w.sheet(), None);
    assert_eq!(
        w.model(&app, |d| d.status().map(String::from)).as_deref(),
        Some("There is no take 301 on this track.")
    );
    assert!(w.fake.edits().is_empty());
}

/// No per-frame session reads: an open header menu with Takes expanded
/// calls nothing as the window redraws.
#[gpui::test]
fn a_steady_window_rebuilds_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let w = &mut s.wins[0];
    w.open_takes("Groove");
    w.cx.run_until_parked();
    let calls = w.fake.calls().len();
    for _ in 0..3 {
        w.cx.update(|_, cx| cx.refresh_windows());
        w.cx.run_until_parked();
    }
    assert_eq!(w.fake.calls().len(), calls, "{:?}", w.fake.calls());
    assert!(w.find("menuitem", "Take 1").is_some(), "still open");
}

/// A track whose strip is in VCAs offers to take it out of each one,
/// after Colour ▸; a track in none has no such line.
#[gpui::test]
fn the_header_menu_takes_the_track_out_of_a_vca(cx: &mut TestAppContext) {
    use vizdaw_ffi::mixer::StripKindRow;
    let f = takes_fake();
    let mut lanes = f.lanes_of(3);
    lanes[0].audio_out = Some(1);
    lanes[1].audio_out = Some(2);
    f.set_lanes(3, lanes);
    f.edit_mixer(|m| {
        for (id, path) in [(5, 1), (6, 2)] {
            m.strips.insert(
                0,
                vizdaw_app::testing::strip_row(id, "Audio", StripKindRow::AudioPath { path }),
            );
        }
        m.vcas = vec![
            vizdaw_app::testing::vca_row(9, "Drums", &[5], 0.0),
            vizdaw_app::testing::vca_row(10, "Low", &[0], 0.0),
        ];
    });
    let mut s = setup(cx, vec![f]);
    let w = &mut s.wins[0];
    w.right_press_row("Groove");
    assert_eq!(
        w.titles(),
        titles_with(&["Colour", "Remove from VCA Drums"], &[])
    );
    w.click("menuitem", "Remove from VCA Drums");
    assert_eq!(w.header_menu(), None);
    let calls = w.fake.run_mixers();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, "mixer.unassign_vca");
    let args = format!("{:?}", calls[0].1);
    assert!(args.contains("Int { value: 9 }"), "{args}");
    assert!(args.contains("Text { value: \"5\" }"), "{args}");
}

/// Colour ▸ on a track that plays through a strip: None, then the eight
/// swatches, the strip's checked; a pick runs `mixer.set_colour` on it.
#[gpui::test]
fn the_header_colour_menu_sets_the_strip_colour(cx: &mut TestAppContext) {
    use vizdaw_ffi::mixer::StripKindRow;
    let f = takes_fake();
    let mut lanes = f.lanes_of(3);
    lanes[0].audio_out = Some(1);
    f.set_lanes(3, lanes);
    f.edit_mixer(|m| {
        m.strips.insert(
            0,
            vizdaw_app::testing::strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 }),
        )
    });
    let mut s = setup(cx, vec![f]);
    let w = &mut s.wins[0];
    w.right_press_row("Groove");
    assert!(w.item("Colour").1, "Groove plays through Audio 1");
    w.click("menuitem", "Colour");
    let titles = w.titles();
    assert_eq!(
        titles[titles_with(&["Colour"], &[]).len()..],
        [
            "None", "Red", "Orange", "Yellow", "Green", "Teal", "Blue", "Purple", "Pink"
        ],
        "{titles:?}"
    );
    assert!(w.item("None").2, "no colour of its own");
    w.click("menuitem", "Teal");
    assert_eq!(w.header_menu(), None);
    assert!(
        w.fake
            .calls()
            .contains(&"set_strip_colour(5,Some(Teal))".to_owned()),
        "{:?}",
        w.fake.calls()
    );
}

/// Hide Track and Lock Track follow Bounce in Place, as in the Track menu.
/// They act on the clicked track, or on the whole selection when it is part
/// of it.
#[gpui::test]
fn the_header_menu_hides_and_locks(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![takes_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    // A song with nothing hidden or locked shows them once they are offered.
    w.right_press_row("Groove");
    let offered = core_control::track_flags::OFFERED;
    assert_eq!(w.find("menuitem", "Hide Track").is_some(), offered);
    assert_eq!(w.find("menuitem", "Lock Track").is_some(), offered);
    w.keys("escape");
    let mut lanes = w.fake.lanes_of(3);
    let mut third = vizdaw_app::testing::lane_row(32, "Pad", false);
    third.locked = true;
    lanes.push(third);
    w.fake.set_lanes(3, lanes);
    w.relanes(&app);
    w.update_model(&app, |d| {
        d.select_track(30, false);
        d.select_track(31, true);
    });
    let locked = |lanes: &[u64], locked| LaneEdit::SetLocked {
        seq: 3,
        lanes: lanes.to_vec(),
        locked,
    };
    // Outside the selection: the clicked track alone.
    w.right_press_row("Pad");
    assert_eq!(
        w.titles(),
        [
            TS,
            EDIT,
            NEW,
            "Takes",
            "Colour",
            BOUNCE,
            "Hide Track",
            "Unlock Track"
        ]
    );
    w.click("menuitem", "Unlock Track");
    assert_eq!(w.header_menu(), None);
    assert_eq!(w.lane_edits(), [locked(&[32], false)]);
    // Part of it: the whole selection, in one step.
    let mut lanes = w.fake.lanes_of(3);
    lanes[2].locked = true;
    w.fake.set_lanes(3, lanes);
    w.relanes(&app);
    w.right_press_row("Chords");
    w.click("menuitem", "Lock Track");
    assert_eq!(w.lane_edits()[1..], [locked(&[30, 31], true)]);
    w.right_press_row("Chords");
    w.click("menuitem", "Hide Track");
    let hide = LaneEdit::SetHidden {
        seq: 3,
        lanes: vec![30, 31],
        hidden: true,
    };
    assert_eq!(w.lane_edits()[2..], [hide]);
}

/// What a lock refuses is dimmed in the menus of a locked track.
#[gpui::test]
fn a_locked_tracks_menu_is_dimmed(cx: &mut TestAppContext) {
    let fake = takes_fake();
    let mut lanes = fake.lanes_of(3);
    lanes[0].locked = true;
    lanes[0].midi_dest = Some(7);
    lanes[0].co_producer = true;
    fake.set_lanes(3, lanes);
    fake.set_destinations(vec![vizdaw_app::testing::ext_dest(
        7,
        "Fake Synth",
        Default::default(),
    )]);
    let mut s = setup(cx, vec![fake]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.right_press_row("Groove");
    for title in [TS, EDIT, NEW, "Takes", "Make Mine"] {
        assert!(!w.item(title).1, "{title} is dimmed");
    }
    for title in ["Unlock Track", "Hide Track"] {
        assert!(w.item(title).1, "{title}");
    }
    w.keys("escape");
    let mut lanes = w.fake.lanes_of(3);
    lanes[0].locked = false;
    w.fake.set_lanes(3, lanes);
    w.relanes(&app);
    w.right_press_row("Groove");
    for title in [TS, EDIT, NEW, "Takes", "Make Mine"] {
        assert!(w.item(title).1, "{title}");
    }
}
