//! The Drum Grid in the bottom pane (Swift `S/DrumGridPane.swift`):
//! Editors › Drum Grid (⌘4), its bar (Paint/Erase, View, Step, Spacing,
//! Length, Vel, Add Row and the Track menu), the empty state, the Drum
//! menu and a saved last editor, driven through GPUI's test platform with
//! the scripted session.

use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::arrangement::RULER_HEIGHT;
use vizdaw_app::drum_grid::{DrumRowKey, DrumView, MAX_TREE_ITEMS, drum_quantize_choices};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, PaneView, Tool};
use vizdaw_app::testing::{FakeSession, beat_row, demo_fake, drum_fake, lane_row, roll_fake};
use vizdaw_app::{DocSession as _, DocumentStore};
use vizdaw_ffi::drum::{DrumEdit, DrumPaintHitRow};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, LaneRef};
use vizdaw_ffi::selection::TickRange;
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_gpui::menus::{self, ItemSpec};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

const GRID: &str = "Drum Grid";
const ROWS: &str = "Drum Rows";
const PANE: &str = "Bottom Pane";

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

/// The grid on Drums (`Lane{3,40}`), calls cleared.
fn drums_grid(cx: &mut TestAppContext) -> Setup {
    let mut s = setup(cx, drum_fake());
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 40 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    s.fake.clear_calls();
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

    /// The `role` labelled `label` in the bottom pane.
    fn in_pane(&mut self, role: &str, label: &str) -> Option<Element> {
        let p = self.find("group", PANE)?;
        self.elements().into_iter().find(|e| {
            e.path.len() > p.path.len()
                && e.path.starts_with(&p.path)
                && e.role == role
                && e.label == label
        })
    }

    fn control(&mut self, role: &str, label: &str) -> Element {
        self.in_pane(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in the bottom pane"))
    }

    fn has(&mut self, role: &str, label: &str) -> bool {
        self.in_pane(role, label).is_some()
    }

    fn value(&mut self, role: &str, label: &str) -> Option<String> {
        self.control(role, label).value
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn click_at(&mut self, position: gpui::Point<Pixels>, count: usize) {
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
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let e = self.control(role, label);
        self.click_at(e.bounds.center(), 1);
    }

    /// Opens picker `menu` and picks `item`.
    fn pick(&mut self, menu: &str, item: &str) {
        self.click("menu", menu);
        let e = self
            .find("menuitem", item)
            .unwrap_or_else(|| panic!("no menuitem {item:?} in {menu}"));
        self.click_at(e.bounds.center(), 1);
    }

    fn edits(&self) -> Vec<EditCommand> {
        self.fake.edits()
    }

    /// Saves to a temporary file and answers the `ui.json` written.
    fn saved_layout(&mut self, name: &str) -> serde_json::Value {
        let path = std::env::temp_dir().join(name);
        let doc = self.doc();
        self.app
            .update(&mut self.cx, |a, _| a.save_as(doc, &path))
            .expect("saved");
        serde_json::from_str(&self.fake.layout().expect("a stored layout")).unwrap()
    }

    fn menu_model(&mut self) -> menus::MenuModel {
        let keymap = self.app.read_with(&self.cx, |a, _| a.keys.keymap().clone());
        self.model(|d| menus::menu_model(Some(d), &keymap))
    }
}

fn mark(lane: u64) -> EditCommand {
    EditCommand::Drum {
        edit: DrumEdit::MarkLane {
            seq: 3,
            lane,
            drum: true,
        },
    }
}

#[gpui::test]
fn editors_drum_grid_opens_the_grid(cx: &mut TestAppContext) {
    let mut s = setup(cx, drum_fake());
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 40 },
            Some(DetailEditorKind::PianoRoll),
        )
    });
    assert!(s.find("group", GRID).is_none());
    s.keys("secondary-4");
    assert_eq!(s.model(|d| d.detail_kind_name()), "drum_grid");
    assert!(s.has("group", GRID), "the grid shows");
    assert!(s.has("group", ROWS), "its row headers show");
    assert_eq!(s.value("menu", "View").as_deref(), Some("Step Matrix"));
    assert_eq!(s.value("menu", "Step").as_deref(), Some("1/16"));
    assert_eq!(s.value("menu", "Spacing").as_deref(), Some("1/16"));
    assert_eq!(s.value("menu", "Length").as_deref(), Some("1/32"));
    assert!(s.has("text", "Vel 100"));
    assert!(s.control("button", "Paint").selected);
    assert!(!s.control("button", "Erase").selected);
    assert_eq!(s.value("menu", "Track").as_deref(), Some("Drums: Off"));
    assert!(s.has("button", "Add Row"));
    // The bottom pane's picker offers it.
    let picker = s.find("button", PANE).expect("the bottom pane's picker");
    assert_eq!(picker.value.as_deref(), Some("Drum Grid"));
}

#[gpui::test]
fn bar_changes_are_saved_with_the_project(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.pick("View", "Timeline");
    assert_eq!(s.value("menu", "View").as_deref(), Some("Timeline"));
    s.pick("Step", "1/8");
    s.pick("Spacing", "1/32");
    s.pick("Length", "1/64");
    assert_eq!(s.value("menu", "Step").as_deref(), Some("1/8"));
    let saved = s.saved_layout("vizdaw-drum-bar.vizdaw");
    assert_eq!(saved["drumGrid"]["view"], "timeline");
    assert_eq!(saved["drumGrid"]["step"], 7_680);
    assert_eq!(saved["drumGrid"]["spacing"], 1_920);
    assert_eq!(saved["drumGrid"]["duration"], 960);
    s.click("button", "Erase");
    assert_eq!(s.model(|d| d.tool()), Tool::Eraser);
    assert!(s.control("button", "Erase").selected);
    assert!(!s.control("button", "Paint").selected);
    s.click("button", "Paint");
    assert_eq!(s.model(|d| d.tool()), Tool::Pencil);
}

#[gpui::test]
fn the_velocity_stepper_stops_at_its_ends(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    for _ in 0..6 {
        s.click("button", "Increase Velocity");
    }
    assert!(s.has("text", "Vel 124"));
    s.click("button", "Increase Velocity");
    assert!(s.has("text", "Vel 127"));
    s.click("button", "Increase Velocity");
    assert!(s.has("text", "Vel 127"), "it stops at 127");
    s.update_model(|d| d.update_drum_settings(|g| g.velocity = 3));
    s.click("button", "Decrease Velocity");
    assert!(s.has("text", "Vel 1"));
    s.click("button", "Decrease Velocity");
    assert!(s.has("text", "Vel 1"), "it stops at 1");
}

#[gpui::test]
fn the_track_menu_sets_quantize_and_nudges(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let swing = drum_quantize_choices()
        .iter()
        .find(|c| c.title == "1/8 Swing 66%")
        .expect("a swing choice")
        .clone();
    s.click("menu", "Track");
    assert!(s.find("text", "Play Quantize").is_some());
    assert!(s.find("text", "Nudge: 0 ticks").is_some());
    assert!(s.find("menuitem", "Off").unwrap().selected);
    let e = s.find("menuitem", "1/8 Swing 66%").unwrap();
    s.click_at(e.bounds.center(), 1);
    assert_eq!(
        s.edits(),
        [EditCommand::Lane {
            edit: LaneEdit::SetPlayQuantize {
                seq: 3,
                lane: 40,
                quantize: swing.quantize,
            }
        }]
    );
    let n = s.edits().len();
    s.pick("Track", "Nudge Later");
    assert_eq!(
        s.edits()[n..],
        [EditCommand::Lane {
            edit: LaneEdit::SetPlayShift {
                seq: 3,
                lane: 40,
                shift: 120,
            }
        }]
    );
}

#[gpui::test]
fn add_row_adds_the_next_kit_row(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.click("button", "Add Row");
    assert_eq!(
        s.edits(),
        [EditCommand::Drum {
            edit: DrumEdit::AddRow {
                seq: 3,
                lane: 40,
                name: "Closed Hat".into(),
                note: 42,
                dest: None,
            }
        }]
    );
}

#[gpui::test]
fn a_sequence_without_drum_tracks_offers_its_tracks(cx: &mut TestAppContext) {
    let fake = drum_fake();
    fake.set_drum_lanes(3, vec![]);
    let mut s = setup(cx, fake);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    assert!(s.has("text", "Choose a Track"));
    assert!(s.has(
        "text",
        "The Drum Grid edits a MIDI or Instrument track as drum rows."
    ));
    for t in ["Groove", "Drums", "Perc"] {
        assert!(s.has("button", t), "{t}");
    }
    assert!(!s.has("button", "Vocals"), "an audio track is not offered");
    assert!(!s.has("group", GRID));
    assert!(!s.has("menu", "Track"), "no current track");
    s.fake.clear_calls();
    s.click("button", "Groove");
    assert_eq!(s.edits(), [mark(30)]);
    assert_eq!(
        s.model(|d| d.layout().detail.as_ref().map(|d| d.target)),
        Some(EditorTarget::Lane { seq: 3, lane: 30 })
    );

    // Every track audio: nothing to offer.
    let audio = |id, name| LaneRow {
        kind: TrackKindRow::Audio,
        ..lane_row(id, name, false)
    };
    let fake = drum_fake();
    fake.set_drum_lanes(3, vec![]);
    fake.set_lanes(3, vec![audio(30, "Groove"), audio(42, "Vocals")]);
    let mut s = setup(cx, fake);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    assert!(s.has("text", "No MIDI or Instrument Tracks"));
    assert!(s.has(
        "text",
        "Add a MIDI or Instrument track to edit it as drums."
    ));
    assert!(!s.has("text", "Choose a Track"));
}

/// The items of the MIDI menu's submenu `title`.
fn midi_submenu(m: &vizdaw_gpui::menus::MenuModel, title: &str) -> Vec<ItemSpec> {
    m.menus
        .iter()
        .find(|m| m.title == "MIDI")
        .expect("a MIDI menu")
        .items
        .iter()
        .find_map(|i| match i {
            ItemSpec::Submenu {
                title: t, items, ..
            } if t == title => Some(items.clone()),
            _ => None,
        })
        .expect("the submenu")
}

#[gpui::test]
fn the_drum_menu_is_in_the_menu_bar(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let m = s.menu_model();
    let drum = midi_submenu(&m, "Drum");
    let items: Vec<(Option<&str>, Option<bool>)> = drum
        .iter()
        .map(|i| match i {
            ItemSpec::Command { title, checked, .. } => (Some(title.as_str()), *checked),
            _ => (None, None),
        })
        .collect();
    assert_eq!(
        items,
        [
            (Some("Add Drum Row"), None),
            (Some("Show Velocity"), Some(false)),
            (Some("Split Row to Own Track"), None),
            (Some("Remove Drum Row"), None),
            (None, None),
            (Some("Timeline View"), Some(false)),
        ]
    );
    // The Editors menu lists the grid after the Strip Chart.
    let editors = m.menus.iter().find(|m| m.title == "Editors").unwrap();
    let ids: Vec<&str> = editors
        .items
        .iter()
        .filter_map(|i| match i {
            ItemSpec::Command { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let chart = ids
        .iter()
        .position(|i| *i == "editors.strip_chart")
        .unwrap();
    assert_eq!(ids[chart + 1], "editors.drum_grid");

    // The menu runs on the grid: Timeline View checks.
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("drum.timeline".to_owned()));
    s.cx.run_until_parked();
    assert_eq!(s.value("menu", "View").as_deref(), Some("Timeline"));
    let m = s.menu_model();
    let drum = midi_submenu(&m, "Drum");
    assert!(drum.iter().any(|i| matches!(
        i,
        ItemSpec::Command { title, checked: Some(true), .. } if title == "Timeline View"
    )));
}

/// A song saved with the Drum Grid as its last editor: a block's
/// double-click opens the grid, which marks the MIDI track a drum track
/// (Review Focus 3).
#[gpui::test]
fn a_saved_drum_grid_last_editor_opens_the_grid(cx: &mut TestAppContext) {
    let fake = roll_fake();
    fake.set_layout(Some(r#"{"lastKind":"drumGrid"}"#));
    let mut s = setup(cx, fake);
    let block = s
        .find("button", "Block on Chords, bar 1, 1 event")
        .expect("the Chords block")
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
    assert_eq!(s.model(|d| d.detail_kind_name()), "drum_grid");
    assert_eq!(s.edits().last(), Some(&mark(31)));
    let saved = s.saved_layout("vizdaw-saved-drum-grid.vizdaw");
    assert_eq!(saved["lastKind"], "drumGrid");
}

// ---- The canvas (Swift `T/DrumGridViewTests.swift`) ----
//
// Points are canvas content points: x from the canvas's left edge, y
// below the ruler. At the default 96 ticks a point a sixteenth is 40
// points. The bands: header 0–22, Kick 22–42, Snare 42–62 (to 90 with its
// velocity lane), Perc's header 62–84, Clap 84–104, the new-track band.

const Q: i64 = 15_360;
const S16: i64 = Q / 4;

/// Swift's `paint` (`T/DrumGridViewTests.swift:29-35`): row 2 (Snare) of
/// Drums at velocity 100 unless given.
fn paint(ticks: &[i64], velocity: u16, row: u64) -> EditCommand {
    EditCommand::Drum {
        edit: DrumEdit::Paint {
            seq: 3,
            lane: 40,
            row,
            hits: ticks
                .iter()
                .map(|&tick| DrumPaintHitRow { tick, velocity })
                .collect(),
            window: S16,
            duration: Q / 8,
        },
    }
}

fn snare(ticks: &[i64]) -> EditCommand {
    paint(ticks, 100 << 9, 2)
}

/// The grid on Drums with Snare's velocity lane shown.
fn velocity_grid(cx: &mut TestAppContext) -> Setup {
    let f = drum_fake();
    let mut lanes = f.drum_lanes(3).expect("the drum lanes");
    lanes[0].rows[1].show_velocity = true;
    f.set_drum_lanes(3, lanes);
    let mut s = setup(cx, f);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 40 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    s.fake.clear_calls();
    s
}

/// ⌘ on macOS, ⌃ elsewhere, as `menus::secondary!`.
fn secondary_mods() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    }
}

impl Setup {
    /// Window point of canvas content point `(x, y)` (below the ruler).
    fn at(&mut self, x: f32, y: f32) -> gpui::Point<Pixels> {
        let o = self.control("group", GRID).bounds.origin;
        point(o.x + px(x), o.y + px(RULER_HEIGHT + y))
    }

    fn down(&mut self, at: gpui::Point<Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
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

    /// The labels of the `button`s under "Drum Grid".
    fn tree_buttons(&mut self) -> Vec<Element> {
        let g = self.control("group", GRID);
        self.elements()
            .into_iter()
            .filter(|e| {
                e.path.len() > g.path.len() && e.path.starts_with(&g.path) && e.role == "button"
            })
            .collect()
    }

    fn tree_labels(&mut self) -> Vec<String> {
        self.tree_buttons().into_iter().map(|e| e.label).collect()
    }

    /// Neither a stroke nor a gesture is left.
    fn no_stroke(&mut self) -> bool {
        self.model(|d| d.gesture().is_none() && d.drum_stroke().is_none())
    }

    /// A paint stroke held from (5, 50) to (125, 70), its gesture open.
    fn mid_stroke(&mut self) -> gpui::Point<Pixels> {
        let (from, to) = (self.at(5., 50.), self.at(125., 70.));
        self.down(from);
        self.move_to(to);
        assert!(self.model(|d| d.gesture().is_some()), "the gesture opened");
        to
    }

    /// After a stroke was cancelled: no undo step, and the release sends
    /// nothing.
    fn assert_cancelled(&mut self, to: gpui::Point<Pixels>) {
        assert_eq!(self.last_edit_call().as_deref(), Some("abort_edit"));
        assert!(!self.edit_calls().iter().any(|c| c == "end_edit"));
        assert!(self.no_stroke());
        let n = self.edit_calls().len();
        self.up(to);
        assert_eq!(self.edit_calls().len(), n, "the release sends nothing");
    }
}

#[gpui::test]
fn a_click_on_an_empty_cell_paints_it(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let at = s.at(85., 50.);
    s.down(at);
    s.up(at);
    assert_eq!(s.fake.gesture_edits().last(), Some(&snare(&[2 * S16])));
    assert_eq!(
        s.edit_calls(),
        ["begin_edit(Paint Drum Hits)", "edit_gesture", "end_edit"]
    );
    assert_eq!(
        s.model(|d| d.drum_selected_row()),
        Some(DrumRowKey { lane: 40, row: 2 })
    );
}

#[gpui::test]
fn a_drag_paints_a_run_and_escape_takes_it_back(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let to = s.mid_stroke();
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&snare(&[0, S16, 2 * S16, 3 * S16])),
        "the stroke stays on its row"
    );
    s.keys("escape");
    s.assert_cancelled(to);
}

#[gpui::test]
fn the_eraser_erases_the_hits_it_crosses(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.update_model(|d| d.set_tool(Tool::Eraser));
    s.fake.clear_calls();
    let (from, to) = (s.at(5., 30.), s.at(165., 30.));
    s.down(from);
    s.move_to(to);
    s.up(to);
    assert_eq!(
        s.edit_calls().first().map(String::as_str),
        Some("begin_edit(Erase Drum Hits)")
    );
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete {
                events: vec![11, 12]
            }
        })
    );
}

#[gpui::test]
fn a_shown_velocity_lane_sets_the_velocity_from_the_height(cx: &mut TestAppContext) {
    let mut s = velocity_grid(cx);
    // The Snare band is 42–90: its top is 127.
    let at = s.at(85., 42.);
    s.down(at);
    s.up(at);
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&paint(&[2 * S16], 127 << 9, 2))
    );
    // Header, Kick, Snare with its lane, header, Clap, new-track band.
    assert_eq!(s.model(|d| d.drum_layout().height), 160.);
}

#[gpui::test]
fn cells_and_hits_are_in_the_tree_and_a_click_toggles(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    assert_eq!(
        s.tree_labels().first().map(String::as_str),
        Some("Kick, bar 1 beat 1, on, velocity 100")
    );
    let off = s
        .tree_buttons()
        .into_iter()
        .find(|e| e.label == "Snare, bar 1 beat 1 tick 7680, off")
        .expect("the empty Snare cell");
    s.click_at(off.bounds.center(), 1);
    assert_eq!(s.fake.gesture_edits().last(), Some(&snare(&[2 * S16])));
    s.update_model(|d| d.update_drum_settings(|g| g.view = DrumView::Timeline));
    assert_eq!(
        s.tree_labels(),
        [
            "Kick, bar 1 beat 1, on, velocity 100",
            "Kick, bar 1 beat 2, on, velocity 100",
            "Snare, bar 1 beat 2, on, velocity 100",
        ]
    );
}

/// Review Focus 1: the detail switched away or closed, the bottom pane
/// on another view or hidden, the window losing the keyboard, closing,
/// and the track removed: no open edit and no undo step stays.
#[gpui::test]
fn leaving_the_pane_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let to = s.mid_stroke();
    s.update_model(|d| d.show_detail(DetailEditorKind::List));
    s.assert_cancelled(to);

    let mut s = drums_grid(cx);
    let to = s.mid_stroke();
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    s.assert_cancelled(to);
}

#[gpui::test]
fn closing_the_detail_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let to = s.mid_stroke();
    s.update_model(|d| d.close_detail());
    s.assert_cancelled(to);
}

#[gpui::test]
fn another_bottom_view_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let to = s.mid_stroke();
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.view = PaneView::Mixer));
    assert_eq!(
        s.model(|d| d.detail_kind_name()),
        "drum_grid",
        "the detail stays"
    );
    s.assert_cancelled(to);
}

#[gpui::test]
fn hiding_the_bottom_pane_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let to = s.mid_stroke();
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.shown = false));
    s.assert_cancelled(to);
}

#[gpui::test]
fn closing_the_window_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.mid_stroke();
    s.window
        .update(&mut s.cx, |_, window, _| window.remove_window())
        .unwrap();
    s.cx.run_until_parked();
    // The window is gone: only the edit calls can be checked.
    assert_eq!(s.last_edit_call().as_deref(), Some("abort_edit"));
    assert!(!s.edit_calls().iter().any(|c| c == "end_edit"));
}

/// A press off a row (the ruler, a header band, the new-track band)
/// cancels a stroke whose release was lost (Swift's `ToolMachine.down`).
#[gpui::test]
fn a_ruler_or_header_press_cancels_a_stroke_whose_release_was_lost(cx: &mut TestAppContext) {
    // (ruler, Perc's header band, the new-track band)
    for y in [-10., 70., 110.] {
        let mut s = drums_grid(cx);
        s.mid_stroke();
        // The release went elsewhere: a new press lands off the rows.
        let at = s.at(200., y);
        s.down(at);
        assert_eq!(
            s.last_edit_call().as_deref(),
            Some("abort_edit"),
            "at y {y}"
        );
        assert!(s.no_stroke(), "at y {y}");
        let n = s.edit_calls().len();
        let to = s.at(260., y);
        s.move_to(to);
        s.up(to);
        assert_eq!(s.edit_calls().len(), n, "at y {y}: nothing after");
        assert!(!s.edit_calls().iter().any(|c| c == "end_edit"));
    }
}

/// The stroke's track removed under it, with its gesture open and before
/// the dead zone.
#[gpui::test]
fn removing_the_track_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    fn remove_drums(s: &mut Setup) {
        let mut snap = s.fake.snap();
        snap.version += 1;
        snap.lane_revs.retain(|r| r.lane != 40);
        s.fake.set_idle(Some(snap));
        s.update_model(|d| {
            d.idle();
        });
    }
    let mut s = drums_grid(cx);
    let to = s.mid_stroke();
    remove_drums(&mut s);
    s.assert_cancelled(to);

    let mut s = drums_grid(cx);
    let (from, to) = (s.at(5., 50.), s.at(125., 50.));
    s.down(from);
    remove_drums(&mut s);
    s.move_to(to);
    s.up(to);
    assert!(s.edit_calls().is_empty(), "{:?}", s.edit_calls());
    assert!(s.no_stroke());
}

/// Review Focus 5.
#[gpui::test]
fn a_stroke_reads_the_drum_lanes_once(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let reads = s.fake.drum_lanes_reads();
    let from = s.at(5., 50.);
    s.down(from);
    // 20 moves, all in the first cell (its command does not change).
    for i in 0..20 {
        let at = s.at(9. + i as f32, 50.);
        s.move_to(at);
    }
    assert!(s.model(|d| d.gesture().is_some()));
    assert!(
        s.fake.drum_lanes_reads() <= reads + 1,
        "{} reads",
        s.fake.drum_lanes_reads() - reads
    );
}

/// Review Focus 5: the widest zoom.
#[gpui::test]
fn the_tree_lists_at_most_2048_cells(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.update_model(|d| {
        d.update_drum_settings(|g| {
            g.ticks_per_point = 61_440.;
            g.step = 480;
        })
    });
    assert_eq!(s.tree_buttons().len(), MAX_TREE_ITEMS);
}

#[gpui::test]
fn a_ruler_drag_selects_the_range_over_the_drum_tracks(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let (from, to) = (s.at(40., -10.), s.at(200., -10.));
    s.down(from);
    s.move_to(to);
    s.up(to);
    let sel = s.model(|d| d.selection().clone());
    assert!(sel.time_range.is_some());
    assert_eq!(
        sel.lanes,
        [LaneRef { seq: 3, lane: 40 }, LaneRef { seq: 3, lane: 41 }]
    );
    assert!(sel.events.is_empty());
    assert!(s.edit_calls().is_empty());
}

#[gpui::test]
fn the_wheel_zoom_is_saved(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let before = s.model(|d| d.drum_settings().ticks_per_point);
    let at = s.at(100., 30.);
    s.cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(10.))),
        modifiers: secondary_mods(),
        ..Default::default()
    });
    s.cx.run_until_parked();
    let after = s.model(|d| d.drum_settings().ticks_per_point);
    assert_ne!(after, before);
    let axis = s
        .window
        .read_with(&s.cx, |v, _| v.drum_grid().axis().ticks_per_point())
        .unwrap();
    assert_eq!(axis, after);
}

// ---- The row headers (Swift `T/DrumGridViewTests.swift`) ----
//
// Header points: x from the headers' left edge, y in content points (the
// headers' y less the ruler), as the canvas's.

fn drum(edit: DrumEdit) -> EditCommand {
    EditCommand::Drum { edit }
}

/// The row menu's items, in order (`E/DrumRowHeaderView.swift:222-236`).
const ROW_MENU: [&str; 5] = [
    "Rename\u{2026}",
    "Change Note\u{2026}",
    "Show Velocity",
    "Split Row to Own Track",
    "Remove Row",
];

impl Setup {
    /// Window point of header point `(x, y)`.
    fn header_at(&mut self, x: f32, y: f32) -> gpui::Point<Pixels> {
        let o = self.control("group", ROWS).bounds.origin;
        point(o.x + px(x), o.y + px(RULER_HEIGHT + y))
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

    /// The row being renamed.
    fn drum_renaming(&mut self) -> Option<DrumRowKey> {
        self.window
            .read_with(&self.cx, |v, _| v.drum_renaming())
            .unwrap()
    }

    /// The `button`s under "Drum Rows".
    fn row_buttons(&mut self) -> Vec<Element> {
        let g = self.control("group", ROWS);
        self.elements()
            .into_iter()
            .filter(|e| {
                e.path.len() > g.path.len() && e.path.starts_with(&g.path) && e.role == "button"
            })
            .collect()
    }

    /// The open menu's items.
    fn menu_items(&mut self) -> Vec<Element> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .collect()
    }

    fn choose(&mut self, item: &str) {
        let e = self
            .find("menuitem", item)
            .unwrap_or_else(|| panic!("no menuitem {item:?}"));
        self.click_at(e.bounds.center(), 1);
    }

    /// The rows of the first two tracks swap Kick and Snare (a fresh
    /// read).
    fn swap_kick_and_snare(&mut self) {
        let mut lanes = self.fake.drum_lanes(3).expect("the drum lanes");
        lanes[0].rows.swap(0, 1);
        self.fake.set_drum_lanes(3, lanes);
        self.update_model(|d| {
            d.mark_drum_lane(3, 30, true);
        });
        assert_eq!(self.model(|d| d.drum_row(0, 0)).unwrap().name, "Snare");
    }
}

#[gpui::test]
fn a_row_header_drag_moves_the_row_and_a_double_click_renames(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    // Kick dragged onto Clap (content 84–104): into Perc.
    let (from, to) = (s.header_at(20., 30.), s.header_at(20., 95.));
    s.down(from);
    s.move_to(to);
    s.up(to);
    assert_eq!(
        s.edits().last(),
        Some(&drum(DrumEdit::MoveRowToLane {
            seq: 3,
            lane: 40,
            row: 1,
            to_lane: 41,
        }))
    );
    // A press without a drag only selects.
    let n = s.edits().len();
    let snare = s.header_at(20., 50.);
    s.click_at(snare, 1);
    assert_eq!(s.edits().len(), n);
    assert_eq!(
        s.model(|d| d.drum_selected_row()),
        Some(DrumRowKey { lane: 40, row: 2 })
    );
    // A double-click renames.
    s.click_at(snare, 2);
    assert_eq!(s.drum_renaming(), Some(DrumRowKey { lane: 40, row: 2 }));
    assert!(!s.model(|d| d.transport_keys_enabled()));
    s.cx.simulate_input("Rim");
    s.keys("enter");
    assert_eq!(
        s.edits().last(),
        Some(&drum(DrumEdit::RenameRow {
            seq: 3,
            lane: 40,
            row: 2,
            name: "Rim".into(),
        }))
    );
    assert_eq!(s.edits().len(), n + 1);
    assert_eq!(s.drum_renaming(), None);
    assert!(s.model(|d| d.transport_keys_enabled()));
    // The row menu, a separator after its third item.
    let kick = s.header_at(20., 30.);
    s.right_click_at(kick);
    let items = s.menu_items();
    assert_eq!(
        items.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(),
        ROW_MENU
    );
    let gap = |a: &Element, b: &Element| f32::from(b.bounds.top() - a.bounds.bottom());
    assert!(
        gap(&items[2], &items[3]) > gap(&items[0], &items[1]),
        "a separator after Show Velocity"
    );
    assert!(gap(&items[3], &items[4]) < gap(&items[2], &items[3]));
    s.keys("escape");
    assert!(s.menu_items().is_empty(), "Escape closes the menu");
    // The tree.
    assert_eq!(
        s.row_buttons()
            .iter()
            .map(|e| e.label.as_str())
            .filter(|l| !l.starts_with("Note of "))
            .collect::<Vec<_>>(),
        [
            "Kick, C2, Drums, Kit",
            "Snare, D2, Drums, Kit",
            "Clap, D#2, Perc, Kit"
        ]
    );
    let named = |s: &mut Setup| -> Vec<_> {
        let mut rows = s.row_buttons();
        rows.retain(|e| !e.label.starts_with("Note of "));
        rows
    };
    let selected: Vec<bool> = named(&mut s).iter().map(|e| e.selected).collect();
    assert_eq!(selected, [true, false, false], "Kick was selected last");
    // Pressing one selects it (a real click at its centre).
    let clap = named(&mut s)[2].clone();
    s.click_at(clap.bounds.center(), 1);
    assert_eq!(
        s.model(|d| d.drum_selected_row()),
        Some(DrumRowKey { lane: 41, row: 3 })
    );
    assert_eq!(s.edits().len(), n + 1, "a press sends nothing");
}

#[gpui::test]
fn escape_in_the_rename_field_cancels_the_rename(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let snare = s.header_at(20., 50.);
    s.click_at(snare, 2);
    assert!(s.drum_renaming().is_some());
    s.cx.simulate_input("Rim");
    s.keys("escape");
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert_eq!(s.drum_renaming(), None, "the field is gone");
    assert!(s.model(|d| d.transport_keys_enabled()));
    assert_eq!(s.model(|d| d.drum_row(0, 1)).unwrap().name, "Snare");
    // A blur commits.
    s.click_at(snare, 2);
    s.cx.simulate_input("Rim");
    let canvas = s.at(85., -10.);
    s.click_at(canvas, 1);
    assert_eq!(s.drum_renaming(), None);
    assert_eq!(
        s.edits(),
        [drum(DrumEdit::RenameRow {
            seq: 3,
            lane: 40,
            row: 2,
            name: "Rim".into(),
        })]
    );
}

/// Ruling 9: the grid leaving its pane ends the rename without renaming.
#[gpui::test]
fn leaving_the_pane_ends_the_rename_without_renaming(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let snare = s.header_at(20., 50.);
    s.click_at(snare, 2);
    s.cx.simulate_input("Rim");
    s.update_model(|d| d.show_detail(DetailEditorKind::List));
    assert_eq!(s.drum_renaming(), None);
    assert!(s.model(|d| d.transport_keys_enabled()));
    assert!(s.edits().is_empty(), "{:?}", s.edits());

    let mut s = drums_grid(cx);
    let snare = s.header_at(20., 50.);
    s.click_at(snare, 2);
    s.cx.simulate_input("Rim");
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.shown = false));
    assert_eq!(s.drum_renaming(), None);
    assert!(s.model(|d| d.transport_keys_enabled()));
    assert!(s.edits().is_empty(), "{:?}", s.edits());
}

/// A locked track's row is selected by a press on its header, and a drag
/// ends at its first move: no drop line, one message, no edit.
#[gpui::test]
fn a_locked_tracks_row_header_does_not_drag(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.update_model(|d| {
        d.edit(EditCommand::Lane {
            edit: LaneEdit::SetLocked {
                seq: 3,
                lanes: vec![40],
                locked: true,
            },
        });
    });
    let (edits, sets) = (s.edits().len(), s.model(|d| d.status_sets()));
    let from = s.header_at(20., 30.);
    s.down(from);
    assert_eq!(
        s.model(|d| d.drum_selected_row()),
        Some(DrumRowKey { lane: 40, row: 1 })
    );
    assert_eq!(s.model(|d| d.status_sets()), sets);
    for y in [60., 80., 95.] {
        let to = s.header_at(20., y);
        s.move_to(to);
        assert_eq!(s.model(|d| d.status_sets()), sets + 1);
        let dragging = s.window.read_with(&s.cx, |v, _| v.drum_row_dragging());
        assert!(!dragging.unwrap());
    }
    let to = s.header_at(20., 95.);
    s.up(to);
    assert_eq!(s.edits().len(), edits, "{:?}", s.edits());
    let said = s.model(|d| d.status().map(str::to_owned)).unwrap();
    assert!(said.ends_with(" is locked. Nothing was changed."), "{said}");
}

/// Review Focus 1.
#[gpui::test]
fn escape_during_a_row_header_drag_drops_nothing(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let (from, to) = (s.header_at(20., 30.), s.header_at(20., 95.));
    s.down(from);
    s.move_to(to);
    s.keys("escape");
    s.up(to);
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    // With the keyboard still on the headers, Escape cancels the grid's
    // open stroke.
    s.update_model(|d| {
        d.drum_stroke_began(0, 1, 0, 0, 384, None, false);
        d.drum_stroke_moved(3 * S16, 384, None);
    });
    assert!(s.model(|d| d.gesture().is_some()), "the gesture opened");
    s.keys("escape");
    assert_eq!(s.last_edit_call().as_deref(), Some("abort_edit"));
    assert!(s.no_stroke());
}

/// A header press, as any new press, first cancels a stroke whose release
/// was lost.
#[gpui::test]
fn a_header_press_cancels_a_stroke_whose_release_was_lost(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.mid_stroke();
    let at = s.header_at(20., 30.);
    s.down(at);
    assert_eq!(s.last_edit_call().as_deref(), Some("abort_edit"));
    assert!(s.no_stroke());
    s.up(at);
    assert!(!s.edit_calls().iter().any(|c| c == "end_edit"));
}

#[gpui::test]
fn the_row_menu_shows_velocity_and_splits(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let snare = s.header_at(20., 50.);
    s.right_click_at(snare);
    assert_eq!(
        s.model(|d| d.drum_selected_row()),
        Some(DrumRowKey { lane: 40, row: 2 })
    );
    assert!(!s.find("menuitem", "Show Velocity").unwrap().selected);
    s.choose("Show Velocity");
    assert_eq!(
        s.edits().last(),
        Some(&drum(DrumEdit::ShowVelocity {
            seq: 3,
            lane: 40,
            row: 2,
            show: true,
        }))
    );
    assert!(s.menu_items().is_empty(), "the menu closed");
    s.right_click_at(snare);
    s.choose("Split Row to Own Track");
    assert_eq!(
        s.edits().last(),
        Some(&drum(DrumEdit::SplitRow {
            seq: 3,
            lane: 40,
            row: 2,
        }))
    );
    // Rename… opens the field.
    s.right_click_at(snare);
    s.choose("Rename\u{2026}");
    assert_eq!(s.drum_renaming(), Some(DrumRowKey { lane: 40, row: 2 }));

    // A shown velocity lane is checked, and the item hides it.
    let mut s = velocity_grid(cx);
    let snare = s.header_at(20., 50.);
    s.right_click_at(snare);
    assert!(s.find("menuitem", "Show Velocity").unwrap().selected);
    s.choose("Show Velocity");
    assert_eq!(
        s.edits(),
        [drum(DrumEdit::ShowVelocity {
            seq: 3,
            lane: 40,
            row: 2,
            show: false,
        })]
    );
}

/// Review Focus 2: a drop and the row menu act on the row the user acted
/// on, by its ID, after the rows changed under them.
#[gpui::test]
fn a_drop_and_the_row_menu_act_on_the_row_pressed_after_the_rows_reorder(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    // Snare pressed and dragged onto Clap; Kick and Snare swap.
    let (from, to) = (s.header_at(20., 50.), s.header_at(20., 95.));
    s.down(from);
    s.move_to(to);
    s.swap_kick_and_snare();
    s.up(to);
    assert_eq!(
        s.edits().last(),
        Some(&drum(DrumEdit::MoveRowToLane {
            seq: 3,
            lane: 40,
            row: 2,
            to_lane: 41,
        }))
    );

    let mut s = drums_grid(cx);
    // The menu opened on Snare; the rows swap and Kick is selected.
    let snare = s.header_at(20., 50.);
    s.right_click_at(snare);
    s.swap_kick_and_snare();
    s.update_model(|d| d.drum_select(0, 1));
    assert_eq!(
        s.model(|d| d.drum_selected_row()),
        Some(DrumRowKey { lane: 40, row: 1 })
    );
    s.choose("Remove Row");
    assert_eq!(
        s.edits().last(),
        Some(&drum(DrumEdit::RemoveRow {
            seq: 3,
            lane: 40,
            row: 2,
        }))
    );

    // A row gone under its menu: nothing is removed.
    let mut s = drums_grid(cx);
    s.right_click_at(snare);
    let mut lanes = s.fake.drum_lanes(3).expect("the drum lanes");
    lanes[0].rows.retain(|r| r.id != 2);
    s.fake.set_drum_lanes(3, lanes);
    s.update_model(|d| {
        d.mark_drum_lane(3, 30, true);
    });
    s.update_model(|d| d.drum_select(0, 0));
    let n = s.edits().len();
    s.choose("Remove Row");
    assert_eq!(s.edits().len(), n, "{:?}", s.edits());
}

/// Select All (⌘A) with the grid holding the keyboard selects every hit
/// of its drum tracks (not another track's events); a grid with no hits
/// does nothing.
#[gpui::test]
fn select_all_selects_every_hit(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    // The ruler's click takes the keyboard and paints nothing.
    let ruler = s.at(85., -10.);
    s.click_at(ruler, 1);
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    s.keys("secondary-a");
    let sel = s.model(|d| d.selection().clone());
    let mut events = sel.events.clone();
    events.sort_unstable();
    assert_eq!(events, [11, 12, 13]);
    let lanes: Vec<u64> = sel.lanes.iter().map(|l| l.lane).collect();
    assert_eq!(lanes, [40], "Perc has no hits");
    assert!(s.fake.edits().is_empty(), "selecting edits nothing");
}

/// A grid whose tracks have no hits: Select All does nothing.
#[gpui::test]
fn select_all_with_no_hits_does_nothing(cx: &mut TestAppContext) {
    let f = drum_fake();
    let mut lanes = f.drum_lanes(3).expect("the drum lanes");
    for l in &mut lanes {
        for r in &mut l.rows {
            r.hits.clear();
        }
    }
    f.set_drum_lanes(3, lanes);
    let mut s = setup(cx, f);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 40 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    s.fake.clear_calls();
    let ruler = s.at(85., -10.);
    s.click_at(ruler, 1);
    s.keys("secondary-a");
    assert!(s.model(|d| d.selection().events.is_empty()));
    assert!(!s.fake.calls().iter().any(|c| c == "set_selection"));
}

/// A press on a row's note opens every note, the row's checked and one
/// another row plays off; a pick sends one edit, and a name that only
/// said the old note follows. The row menu's Change Note… opens it too.
#[gpui::test]
fn a_rows_note_is_picked_from_its_list(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let label = s
        .elements()
        .iter()
        .find(|e| e.role == "button" && e.label.starts_with("Note of Kick"))
        .expect("the Kick row's note")
        .label
        .clone();
    s.click("button", &label);
    assert_eq!(s.drum_renaming(), None);
    let items = s.menu_items();
    assert_eq!(items.len(), 128);
    assert!(items[36].selected);
    assert!(
        items[36].label.ends_with("36 \u{b7} Kick"),
        "{}",
        items[36].label
    );
    assert!(!items[38].enabled, "{} is Snare's", items[38].label);
    // It opens at the row's note, so the ones above it can be reached.
    let bass = items[35].label.clone();
    s.click("menuitem", &bass);
    assert_eq!(
        s.edits(),
        [drum(DrumEdit::SetRowNote {
            seq: 3,
            lane: 40,
            row: 1,
            note: 35,
            name: Some("Acoustic Bass Drum".into()),
        })]
    );
    assert!(s.menu_items().is_empty(), "the list closed");
    let kick = s.header_at(20., 30.);
    s.right_click_at(kick);
    s.click("menuitem", "Change Note\u{2026}");
    assert_eq!(s.menu_items().len(), 128);
}

/// A right-click on a hit that is not selected selects it, as the Piano
/// Roll's does, so the Modify menu acts on what is under the pointer; one
/// on a selected hit or an empty cell keeps the selection. In both views.
#[gpui::test]
fn a_right_click_selects_the_hit_under_it(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    for view in [DrumView::Matrix, DrumView::Timeline] {
        s.update_model(|d| {
            d.update_drum_settings(|x| x.view = view);
            let mut none = d.selection().clone();
            none.events.clear();
            d.set_selection(none);
        });
        let selected = |s: &mut Setup| s.model(|d| d.selection().events.clone());
        let (first, second, empty) = (s.at(5., 30.), s.at(165., 30.), s.at(85., 30.));
        s.right_click_at(first);
        assert_eq!(selected(&mut s), [11], "{view:?}");
        assert!(!s.menu_items().is_empty(), "the Modify menu is open");
        s.keys("escape");
        s.right_click_at(second);
        assert_eq!(selected(&mut s), [12], "{view:?}");
        let lanes: Vec<u64> = s.model(|d| d.selection().lanes.iter().map(|l| l.lane).collect());
        assert_eq!(lanes, [40]);
        s.keys("escape");
        s.right_click_at(empty);
        assert_eq!(selected(&mut s), [12], "{view:?}: an empty cell");
        s.keys("escape");
        // With more selected, a selected hit keeps them all.
        s.update_model(|d| {
            d.drum_select_all_in(vizdaw_app::editor::DetailSlot::Pane);
        });
        s.right_click_at(first);
        assert_eq!(selected(&mut s).len(), 3, "{view:?}: a selected hit");
        s.keys("escape");
    }
    assert!(s.edits().is_empty(), "nothing is edited");
}

/// A Paste out of the grid's view scrolls to it.
#[gpui::test]
fn a_paste_out_of_view_scrolls_to_it(cx: &mut TestAppContext) {
    use vizdaw_ffi::events::{EventKindRow, EventRow};
    let f = drum_fake();
    f.set_events(
        3,
        40,
        [11, 12, 13]
            .into_iter()
            .map(|id| EventRow::blank(id, 0, EventKindRow::Note))
            .collect(),
    );
    let mut s = setup(cx, f);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 40 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    s.keys("secondary-a");
    s.keys("secondary-c");
    let far = 200 * 61_440;
    s.fake.set_transport(|t| {
        t.seq = Some(3);
        t.tick = far;
    });
    s.keys("secondary-v");
    assert_eq!(s.fake.edit_alls().len(), 1, "pasted");
    let x = s
        .window
        .read_with(&s.cx, |v, _| v.drum_grid().axis().x(far))
        .unwrap();
    assert!((0. ..=20.).contains(&x), "the paste is at {x}");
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
fn the_drum_grids_ruler_shows_and_edits_the_loop(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    let brace = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.drum_grid().loop_brace())
            .unwrap()
    };
    assert_eq!(brace(&mut s), None, "no range, Loop off");
    let before = s.model(|d| d.selection().clone());
    let (from, to) = (s.loop_band(40.), s.loop_band(400.));
    s.down(from);
    s.move_to(to);
    let (making, bright) = brace(&mut s).expect("the drag shows");
    assert!(bright && making.end > making.start);
    assert!(loop_edits(&s.fake).is_empty(), "not before the release");
    s.up(to);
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
        .read_with(&s.cx, |v, _| v.drum_grid().axis().x(making.end))
        .unwrap();
    let (from, to) = (s.loop_band(end), s.loop_band(end + 200.));
    s.down(from);
    s.move_to(to);
    s.up(to);
    let (now, _) = brace(&mut s).unwrap();
    assert_eq!(now.start, making.start);
    assert!(now.end > making.end);
    assert_eq!(loop_edits(&s.fake).last(), Some(&(3, Some(now))));

    // Escape drops a drag; a click locates.
    let (from, to) = (s.loop_band(40.), s.loop_band(300.));
    s.down(from);
    s.move_to(to);
    s.keys("escape");
    s.up(to);
    assert_eq!(loop_edits(&s.fake).len(), 2);
    assert_eq!(brace(&mut s), Some((now, true)));
    s.fake.clear_calls();
    s.down(from);
    s.up(from);
    assert!(s.fake.calls().iter().any(|c| c.starts_with("locate(")));
    assert_eq!(loop_edits(&s.fake).len(), 2);
}

/// Track `lane` hides, by a change from elsewhere.
fn hide(s: &mut Setup, lane: u64) {
    let mut rows = s.fake.lanes_of(3);
    rows.iter_mut().find(|l| l.id == lane).unwrap().hidden = true;
    s.fake.set_lanes(3, rows);
    s.update_model(|d| {
        let mut next = d.snapshot().clone();
        next.version += 1;
        d.apply(next);
    });
}

/// A row's name typed when its track hides is kept.
#[gpui::test]
fn a_typed_row_name_is_kept_when_its_track_hides(cx: &mut TestAppContext) {
    let mut s = drums_grid(cx);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    let snare = s.header_at(20., 50.);
    s.click_at(snare, 2);
    assert_eq!(s.drum_renaming(), Some(DrumRowKey { lane: 40, row: 2 }));
    s.cx.simulate_input("Rim");
    hide(&mut s, 40);
    assert_eq!(s.drum_renaming(), None);
    let named = drum(DrumEdit::RenameRow {
        seq: 3,
        lane: 40,
        row: 2,
        name: "Rim".into(),
    });
    assert_eq!(s.edits().last(), Some(&named));
}

// MARK: Patterns

#[gpui::test]
fn the_drum_grid_shows_a_patterns_hits_dimmed(cx: &mut TestAppContext) {
    let f = drum_fake();
    f.set_events(3, 40, vec![beat_row(5, 0, 1)]);
    let mut s = setup(cx, f);
    let target = EditorTarget::Lane { seq: 3, lane: 40 };
    s.update_model(|d| d.open_detail(target, Some(DetailEditorKind::DrumGrid)));
    let drawn = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.drum_grid().hits_drawn())
            .unwrap()
    };
    let cells = drawn(&mut s);
    assert_eq!(cells.len(), 4, "a cell for each hit: {cells:?}");
    let label = "Kick, notes of a pattern, changed in the Step Editor";
    assert!(s.has("text", label));
    // The rows' own cells say what the track holds, as before.
    let mark = "Kick, bar 1 beat 3, off";
    assert!(s.has("button", mark), "a pattern's hit is not the track's");
    s.update_model(|d| d.update_drum_settings(|x| x.view = DrumView::Timeline));
    let hits = drawn(&mut s);
    assert_eq!(hits.len(), 4);
    assert!(
        hits[0].0.width < cells[0].0.width,
        "a hit is shorter than its cell"
    );
}

/// The Drum Grid on Drums holding `beat`, and its hits' rects and mutes.
fn grid_with(cx: &mut TestAppContext, beat: vizdaw_ffi::events::EventRow, view: DrumView) -> Setup {
    let f = drum_fake();
    f.set_events(3, 40, vec![beat]);
    let mut s = setup(cx, f);
    let target = EditorTarget::Lane { seq: 3, lane: 40 };
    s.update_model(|d| {
        d.update_drum_settings(|x| x.view = view);
        d.open_detail(target, Some(DetailEditorKind::DrumGrid));
    });
    s
}

impl Setup {
    fn pattern_hits(&mut self) -> Vec<(vizdaw_app::arrangement::Rect, bool)> {
        self.window
            .read_with(&self.cx, |v, _| v.drum_grid().hits_drawn())
            .unwrap()
    }
}

const NO_ROW_NOTE: &str = "A pattern on Drums plays notes that have no row here.";

#[gpui::test]
fn the_drum_grid_tells_muted_hits(cx: &mut TestAppContext) {
    for view in [DrumView::Matrix, DrumView::Timeline] {
        let mut beat = beat_row(5, 0, 1);
        beat.pattern.as_mut().unwrap().rows[1].mute = true;
        let mut s = grid_with(cx, beat.clone(), view);
        let muted: Vec<bool> = s.pattern_hits().iter().map(|h| h.1).collect();
        assert_eq!(muted, [false, false, true, true], "{view:?}");
        let says = |row: &str, said: &str| {
            format!("{row}, notes of a pattern{said}, changed in the Step Editor")
        };
        assert!(s.has("text", &says("Kick", "")));
        assert!(s.has("text", &says("Snare", ", muted")));
        beat.mute = true;
        let mut s = grid_with(cx, beat, view);
        assert!(s.pattern_hits().iter().all(|h| h.1));
        assert!(s.has("text", &says("Kick", ", muted")));
    }
}

/// A sounding hit in the cell of a muted one still shows.
#[gpui::test]
fn a_muted_hit_hides_no_sounding_one(cx: &mut TestAppContext) {
    let mut beat = beat_row(5, 0, 1);
    let rows = &mut beat.pattern.as_mut().unwrap().rows;
    rows[1] = rows[0].clone();
    rows[1].id = 2;
    rows[0].mute = true;
    let mut s = grid_with(cx, beat, DrumView::Matrix);
    let hits = s.pattern_hits();
    assert_eq!(hits.iter().filter(|h| h.1).count(), 2, "{hits:?}");
    assert_eq!(hits.iter().filter(|h| !h.1).count(), 2, "{hits:?}");
}

/// A pattern's row with a destination of its own is no row of the track's:
/// it is not drawn on one, and the line under the bar says so.
#[gpui::test]
fn notes_without_a_row_are_said(cx: &mut TestAppContext) {
    let mut beat = beat_row(5, 0, 1);
    let mut s = grid_with(cx, beat.clone(), DrumView::Matrix);
    assert!(!s.has("text", NO_ROW_NOTE));
    beat.pattern.as_mut().unwrap().rows[1].dest = Some(77);
    let mut s = grid_with(cx, beat, DrumView::Matrix);
    assert_eq!(s.pattern_hits().len(), 2, "the kick's");
    assert!(s.has("text", NO_ROW_NOTE));
}

#[gpui::test]
fn a_cell_that_starts_before_the_view_shows(cx: &mut TestAppContext) {
    let mut s = grid_with(cx, beat_row(5, 0, 1), DrumView::Matrix);
    let first = s.pattern_hits()[0].0;
    let layout = s.in_pane("group", GRID).unwrap().bounds;
    s.cx.simulate_event(ScrollEvent {
        position: layout.center(),
        delta: ScrollDelta::Pixels(point(px(-first.x - first.width * 0.8), px(0.))),
        ..Default::default()
    });
    s.cx.run_until_parked();
    let cut = s.pattern_hits()[0].0;
    assert!(cut.x < 0. && cut.x + cut.width > 0., "{cut:?}");
}
