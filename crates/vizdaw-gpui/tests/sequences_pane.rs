//! The left pane's Sequences view (Swift `SequenceSidebar`,
//! `S/SequenceSidebar.swift`) through GPUI's test platform with the
//! scripted session: the two sections, a row's comment, slot and uses, a
//! click that shows the sequence, and the in-place rename.

use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext, WindowHandle, point,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::editor::PaneView;
use vizdaw_app::testing::{FakeCore, FakeSession, audio_fake, block_row, editor_fake, seq};
use vizdaw_ffi::SequenceTemplate;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::snapshot::KeySlotRow;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::sequences_pane::{DELETE_DETAIL, DELETE_QUESTION};
use vizdaw_gpui::sheets::{key_slot, sequence_comment};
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
    let mut s = Setup {
        fake,
        app,
        window,
        cx: vcx,
    };
    s.show_sequences();
    s
}

/// [`setup`] over a scripted core (a MIDI learn can wait in it).
fn setup_core(cx: &mut TestAppContext, fake: FakeSession) -> (Setup, Arc<FakeCore>) {
    let core = Arc::new(FakeCore::new());
    let fake = Arc::new(fake);
    core.hand_out("new_demo", fake.clone());
    let store = DocumentStore::with_core(core.clone());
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
    s.show_sequences();
    (s, core)
}

impl Setup {
    /// What the left pane shows, as `ui.pane` sets it.
    fn show_left(&mut self, view: PaneView) {
        self.update_model(|d| {
            d.update_layout(|l| l.views.current_mut().left.view = view);
        });
    }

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

    fn show_sequences(&mut self) {
        self.update_model(|d| {
            d.update_layout(|l| {
                let left = &mut l.views.current_mut().left;
                left.view = PaneView::Sequences;
                left.shown = true;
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

    fn get(&mut self, role: &str, label: &str) -> Element {
        let all = self.elements();
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
    }

    /// The pane's headers and rows, in drawing order.
    fn list(&mut self) -> Vec<(String, String)> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "header" || e.role == "row")
            .map(|e| (e.role, e.label))
            .collect()
    }

    fn click_row(&mut self, name: &str) {
        let at = self.get("row", name).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn double_click_row(&mut self, name: &str) {
        let position = self.get("row", name).bounds.center();
        for count in [1, 2] {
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

    fn edits(&self) -> Vec<EditCommand> {
        self.fake.edits()
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.get(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn right_click_row(&mut self, name: &str) {
        let at = self.get("row", name).bounds.center();
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// The open menu's titles, in order.
    fn menu(&mut self) -> Vec<String> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| e.label)
            .collect()
    }

    /// Presses on `from`, moves in steps, releases at `to`.
    fn drag(&mut self, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>) {
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        for i in 1..=6 {
            let t = i as f32 / 6.;
            let p = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            self.cx
                .simulate_mouse_move(p, MouseButton::Left, Modifiers::none());
        }
        self.cx
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Drags a row onto the upper (`lower` false) or lower half of another.
    fn drag_row(&mut self, from: &str, onto: &str, lower: bool) {
        let a = self.get("row", from).bounds.center();
        let b = self.get("row", onto).bounds;
        let y = if lower {
            b.origin.y + b.size.height * 0.8
        } else {
            b.origin.y + b.size.height * 0.2
        };
        self.drag(a, point(b.center().x, y));
    }

    fn order(&mut self) -> Vec<u64> {
        self.model(|d| d.layout().sequence_order.clone())
    }

    fn selected_row(&mut self) -> Option<String> {
        self.elements()
            .into_iter()
            .find(|e| e.role == "row" && e.selected)
            .map(|e| e.label)
    }
}

fn delete(seq: u64, delete_references: bool) -> EditCommand {
    EditCommand::Sequence {
        edit: SequenceEdit::Delete {
            seq,
            delete_references,
        },
    }
}

fn rename(seq: u64, name: &str) -> EditCommand {
    EditCommand::Sequence {
        edit: SequenceEdit::Rename {
            seq,
            name: name.into(),
        },
    }
}

fn row(role: &str, label: &str) -> (String, String) {
    (role.to_owned(), label.to_owned())
}

#[gpui::test]
fn the_list_has_two_sections_with_uses(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    assert_eq!(
        s.list(),
        [
            row("header", "Top-level"),
            row("row", "Song"),
            row("header", "Used as reference"),
            row("row", "Beat"),
            row("row", "Groove"),
        ]
    );
    assert!(s.get("row", "Song").selected);
    assert_eq!(
        s.get("row", "Groove").value.as_deref(),
        Some("Used by 2 reference(s)")
    );
    assert_eq!(
        s.get("row", "Beat").value.as_deref(),
        Some("Used by 1 reference(s)")
    );
}

#[gpui::test]
fn a_row_shows_its_comment_and_slot(cx: &mut TestAppContext) {
    let mut groove = seq(2, "Groove", false, 2);
    groove.comment = "verse idea".into();
    groove.keyboard_slot = Some(KeySlotRow {
        key: "a".into(),
        modifiers: 4,
    });
    let f = FakeSession::new(vec![
        seq(1, "Beat", false, 1),
        groove,
        seq(3, "Song", true, 0),
    ]);
    let mut s = setup(cx, f);
    assert_eq!(
        s.get("row", "Groove").value.as_deref(),
        Some("verse idea, ⌥A, Used by 2 reference(s)")
    );
    assert_eq!(s.get("text", "⌥A").value.as_deref(), Some("Keyboard slot"));
    assert_eq!(
        s.get("text", "2").value.as_deref(),
        Some("Used by 2 reference(s)")
    );
}

/// A slot a command has (from a song saved before that command had the
/// key): the command wins, so the row says why the slot does nothing.
#[gpui::test]
fn a_row_says_when_a_command_has_its_slot(cx: &mut TestAppContext) {
    let mut groove = seq(2, "Groove", false, 0);
    // Go to Locator 3's key.
    groove.keyboard_slot = Some(KeySlotRow {
        key: "3".into(),
        modifiers: 0,
    });
    let mut s = setup(cx, FakeSession::new(vec![seq(1, "Song", true, 0), groove]));
    let help = s.get("text", "3").value.unwrap_or_default();
    assert!(help.starts_with("3 is the key of \u{201C}"), "{help}");
    assert!(help.ends_with("Choose another keyboard slot."), "{help}");
    let value = s.get("row", "Groove").value.unwrap_or_default();
    assert!(value.contains(&help), "{value}");
}

#[gpui::test]
fn the_saved_order_orders_each_section(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.update_model(|d| d.update_layout(|l| l.sequence_order = vec![2, 1, 3]));
    assert_eq!(
        s.list(),
        [
            row("header", "Top-level"),
            row("row", "Song"),
            row("header", "Used as reference"),
            row("row", "Groove"),
            row("row", "Beat"),
        ]
    );
}

fn reference_to_groove() -> BlockRow {
    BlockRow {
        kind: BlockKind::Reference,
        label: Some("Groove".into()),
        ref_seq: Some(2),
        ..block_row(0, 1, &[])
    }
}

#[gpui::test]
fn a_click_shows_the_sequence(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.click_row("Beat");
    assert_eq!(s.model(|d| d.selected_seq()), Some(1));
    assert!(s.get("row", "Beat").selected);
    s.update_model(|d| {
        d.choose(Some(3));
        d.open_reference(&reference_to_groove());
    });
    assert_eq!(s.model(|d| d.navigation().len()), 1);
    s.click_row("Song");
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
    assert!(s.model(|d| d.navigation().is_empty()));
}

#[gpui::test]
fn opening_a_reference_selects_its_row(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.update_model(|d| d.open_reference(&reference_to_groove()));
    assert!(s.get("row", "Groove").selected);
    assert!(!s.get("row", "Song").selected);
}

#[gpui::test]
fn a_double_click_renames_in_place(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.double_click_row("Beat");
    assert_eq!(s.model(|d| d.renaming_seq()), Some(1));
    assert_eq!(s.get("textfield", "Name").value.as_deref(), Some("Beat"));
    s.cx.simulate_keystrokes("secondary-a");
    s.cx.simulate_input("Kit");
    s.cx.simulate_keystrokes("enter");
    assert_eq!(s.edits(), [rename(1, "Kit")]);
    assert!(s.find("textfield", "Name").is_none());
    assert_eq!(s.model(|d| d.renaming_seq()), None);
    // Escape leaves it.
    s.double_click_row("Beat");
    s.cx.simulate_input("x");
    s.cx.simulate_keystrokes("escape");
    assert_eq!(s.edits().len(), 1);
    assert!(s.find("textfield", "Name").is_none());
}

#[gpui::test]
fn clicking_another_row_commits_the_rename_to_the_first(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.double_click_row("Beat");
    s.cx.simulate_keystrokes("secondary-a");
    s.cx.simulate_input("Kit");
    s.click_row("Groove");
    assert_eq!(s.edits().last(), Some(&rename(1, "Kit")));
    assert!(!s.edits().iter().any(|e| matches!(
        e,
        EditCommand::Sequence {
            edit: SequenceEdit::Rename { seq: 2, .. }
        }
    )));
    assert_eq!(s.model(|d| d.selected_seq()), Some(2));
    assert!(s.find("textfield", "Name").is_none());
}

#[gpui::test]
fn the_transport_keys_wait_while_a_name_is_typed(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    assert!(s.model(|d| d.transport_keys_enabled()));
    s.double_click_row("Beat");
    assert!(!s.model(|d| d.transport_keys_enabled()));
    s.cx.simulate_keystrokes("enter");
    assert!(s.model(|d| d.transport_keys_enabled()));
}

#[gpui::test]
fn a_rename_cleared_to_blank_sends_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.double_click_row("Beat");
    s.cx.simulate_keystrokes("secondary-a backspace");
    assert_eq!(s.model(|d| d.rename_draft().to_owned()), "");
    s.cx.simulate_keystrokes("enter");
    assert!(s.edits().is_empty());
}

#[gpui::test]
fn closing_commits_a_rename_still_being_typed(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.double_click_row("Beat");
    s.cx.simulate_keystrokes("secondary-a");
    s.cx.simulate_input("Kit");
    s.window
        .update(&mut s.cx, |v, window, cx| v.commit_rename(window, cx))
        .unwrap();
    s.cx.run_until_parked();
    assert_eq!(s.edits(), [rename(1, "Kit")]);
    assert!(s.find("textfield", "Name").is_none());
}

#[gpui::test]
fn a_row_click_acts_on_its_own_window(cx: &mut TestAppContext) {
    let first = Arc::new(editor_fake());
    let second = Arc::new(editor_fake());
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
    let mut shown = vec![];
    for w in [w1, w2] {
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let doc = w.read_with(&vcx, |v, _| v.doc()).unwrap();
        app.update(&mut vcx, |a, cx| {
            a.store.with_document(doc, |d, _| {
                d.update_layout(|l| {
                    let left = &mut l.views.current_mut().left;
                    left.view = PaneView::Sequences;
                    left.shown = true;
                })
            });
            cx.notify();
        });
        vcx.run_until_parked();
        shown.push((w, doc, vcx));
    }
    let (w2, doc2, mut vcx2) = shown.pop().unwrap();
    let (w1, doc1, mut vcx1) = shown.pop().unwrap();
    let point = |w: WindowHandle<DocumentWindow>, vcx: &VisualTestContext, name: &str| {
        w.read_with(vcx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
            .into_iter()
            .find(|e| e.role == "row" && e.label == name)
            .expect("the row")
            .bounds
            .center()
    };
    // A rename in A reaches A's session only.
    let at = point(w1, &vcx1, "Beat");
    for count in [1, 2] {
        vcx1.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse: false,
        });
        vcx1.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
        });
    }
    vcx1.run_until_parked();
    vcx1.simulate_keystrokes("secondary-a");
    vcx1.simulate_input("Kit");
    vcx1.simulate_keystrokes("enter");
    let renames = |f: &Arc<FakeSession>| {
        f.edits()
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    EditCommand::Sequence {
                        edit: SequenceEdit::Rename { .. }
                    }
                )
            })
            .count()
    };
    assert_eq!((renames(&first), renames(&second)), (1, 0));
    // A click in B changes B's shown sequence only.
    let before = app.read_with(&vcx1, |a, _| a.store.document(doc1).unwrap().selected_seq());
    let at = point(w2, &vcx2, "Beat");
    vcx2.simulate_click(at, Modifiers::none());
    vcx2.run_until_parked();
    let (one, two) = app.read_with(&vcx2, |a, _| {
        (
            a.store.document(doc1).unwrap().selected_seq(),
            a.store.document(doc2).unwrap().selected_seq(),
        )
    });
    assert_eq!(one, before);
    assert_eq!(two, Some(1));
}

#[gpui::test]
fn the_list_reads_nothing_per_frame(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.cx.run_until_parked();
    let calls = s.fake.calls().len();
    for _ in 0..10 {
        s.cx.refresh().ok();
        s.cx.run_until_parked();
    }
    assert_eq!(s.fake.calls().len(), calls);
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

#[gpui::test]
fn plus_offers_new_and_the_templates(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.click("button", "New Sequence");
    assert_eq!(s.menu(), strings(&["New Sequence", "New from Template"]));
    s.click("menuitem", "New from Template");
    assert_eq!(
        s.menu(),
        strings(&[
            "New Sequence",
            "New from Template",
            "Empty",
            "Drum Kit",
            "Same Tracks as Beat",
            "Same Tracks as Groove",
            "Same Tracks as Song",
        ])
    );
}

#[gpui::test]
fn drum_kit_makes_and_selects_sequence_1(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    let mut snap = s.fake.snap();
    snap.sequences.push(seq(4, "Sequence 1", true, 0));
    s.fake.bump(snap.clone());
    s.click("button", "New Sequence");
    s.click("menuitem", "New from Template");
    s.click("menuitem", "Drum Kit");
    assert_eq!(
        s.fake.templates(),
        [("Sequence 1".to_owned(), SequenceTemplate::DrumKit)]
    );
    assert_eq!(s.selected_row().as_deref(), Some("Sequence 1"));
    assert!(s.menu().is_empty(), "the menu closed");
    // Same Tracks as Song.
    s.fake.bump(snap);
    s.click("button", "New Sequence");
    s.click("menuitem", "New from Template");
    s.click("menuitem", "Same Tracks as Song");
    assert_eq!(
        s.fake.templates().last().map(|t| t.1),
        Some(SequenceTemplate::SameLanesAs { seq: 3 })
    );
}

#[gpui::test]
fn the_row_menu_offers_swifts_items(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Groove");
    assert_eq!(
        s.menu(),
        strings(&[
            "Rename",
            "Duplicate",
            "Comment\u{2026}",
            "Keyboard Slot\u{2026}",
            "New from Template",
            "Delete\u{2026}",
        ])
    );
    s.click("menuitem", "Duplicate");
    assert_eq!(
        s.edits(),
        [EditCommand::Sequence {
            edit: SequenceEdit::Duplicate { seq: 2 }
        }]
    );
    assert!(s.menu().is_empty());
}

#[gpui::test]
fn the_row_menu_has_a_separator_before_delete(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Groove");
    let delete = s.get("menuitem", "Delete\u{2026}").bounds;
    let template = s.get("menuitem", "New from Template").bounds;
    // The separator is a gap taller than the plain row pitch.
    let rename = s.get("menuitem", "Rename").bounds;
    let pitch = f32::from(template.origin.y - rename.origin.y) / 4.;
    assert!(f32::from(delete.origin.y - template.origin.y) > pitch + 0.5);
}

#[gpui::test]
fn the_row_menu_renames_in_place(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Groove");
    s.click("menuitem", "Rename");
    assert!(s.find("textfield", "Name").is_some());
}

#[gpui::test]
fn comment_and_slot_begin_their_drafts(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Groove");
    s.click("menuitem", "Comment\u{2026}");
    assert_eq!(s.model(|d| d.comment_draft().map(|c| c.seq)), Some(2));
    s.click("button", "Cancel");
    s.right_click_row("Beat");
    s.click("menuitem", "Keyboard Slot\u{2026}");
    assert_eq!(s.model(|d| d.slot_draft().map(|c| c.seq)), Some(1));
}

#[gpui::test]
fn delete_of_an_unused_sequence_needs_no_question(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Song");
    s.click("menuitem", "Delete\u{2026}");
    assert_eq!(s.edits(), [delete(3, false)]);
    assert!(!s.cx.has_pending_prompt());
}

#[gpui::test]
fn delete_asks_for_a_used_sequence_and_cancel_keeps_it(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Beat");
    s.click("menuitem", "Delete\u{2026}");
    assert_eq!(
        s.cx.pending_prompt(),
        Some((DELETE_QUESTION.into(), DELETE_DETAIL.into()))
    );
    s.cx.simulate_prompt_answer("Cancel");
    s.cx.run_until_parked();
    assert!(s.edits().is_empty());
    assert_eq!(s.model(|d| d.pending_delete()), None);
    s.right_click_row("Beat");
    s.click("menuitem", "Delete\u{2026}");
    s.cx.simulate_prompt_answer("Delete");
    s.cx.run_until_parked();
    assert_eq!(s.edits(), [delete(1, true)]);
}

#[gpui::test]
fn the_question_deletes_the_sequence_it_asked_about(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Beat");
    s.click("menuitem", "Delete\u{2026}");
    assert!(s.cx.has_pending_prompt());
    // Another row is shown while the question is up.
    s.update_model(|d| d.choose(Some(2)));
    s.cx.simulate_prompt_answer("Delete");
    s.cx.run_until_parked();
    assert_eq!(s.edits(), [delete(1, true)]);
}

#[gpui::test]
fn the_menus_act_on_their_own_window(cx: &mut TestAppContext) {
    let first = Arc::new(editor_fake());
    let second = Arc::new(editor_fake());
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
    let mut vcxs = vec![];
    for w in [w1, w2] {
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let doc = w.read_with(&vcx, |v, _| v.doc()).unwrap();
        app.update(&mut vcx, |a, cx| {
            a.store.with_document(doc, |d, _| {
                d.update_layout(|l| {
                    let left = &mut l.views.current_mut().left;
                    left.view = PaneView::Sequences;
                    left.shown = true;
                })
            });
            cx.notify();
        });
        vcx.run_until_parked();
        vcxs.push(vcx);
    }
    let mut vcx1 = vcxs.remove(0);
    let at = w1
        .read_with(&vcx1, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap()
        .into_iter()
        .find(|e| e.role == "row" && e.label == "Groove")
        .expect("the row")
        .bounds
        .center();
    vcx1.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx1.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx1.run_until_parked();
    let item = w1
        .read_with(&vcx1, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap()
        .into_iter()
        .find(|e| e.role == "menuitem" && e.label == "Duplicate")
        .expect("the item")
        .bounds
        .center();
    vcx1.simulate_click(item, Modifiers::none());
    vcx1.run_until_parked();
    let dups = |f: &Arc<FakeSession>| {
        f.edits()
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    EditCommand::Sequence {
                        edit: SequenceEdit::Duplicate { .. }
                    }
                )
            })
            .count()
    };
    assert_eq!((dups(&first), dups(&second)), (1, 0));
}

fn set_comment(seq: u64, comment: &str) -> EditCommand {
    EditCommand::Sequence {
        edit: SequenceEdit::SetComment {
            seq,
            comment: comment.into(),
        },
    }
}

fn set_slot(seq: u64, slot: Option<(&str, u8)>) -> EditCommand {
    EditCommand::Sequence {
        edit: SequenceEdit::SetKeyboardSlot {
            seq,
            slot: slot.map(|(key, modifiers)| KeySlotRow {
                key: key.into(),
                modifiers,
            }),
        },
    }
}

impl Setup {
    fn sheet(&mut self) -> Option<String> {
        self.window
            .read_with(&self.cx, |v, _| v.sheet_label())
            .unwrap()
    }

    fn status(&mut self) -> Option<String> {
        self.model(|d| d.status().map(str::to_owned))
    }
}

#[gpui::test]
fn comment_saves_the_typed_text(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Song");
    s.click("menuitem", "Comment\u{2026}");
    assert_eq!(s.sheet().as_deref(), Some(sequence_comment::TITLE));
    // The current selection moves; the sheet still saves to Song.
    s.update_model(|d| d.choose(Some(2)));
    s.cx.simulate_input("verse idea");
    s.click("button", "Save");
    assert_eq!(s.edits(), [set_comment(3, "verse idea")]);
    assert_eq!(s.sheet(), None);
}

#[gpui::test]
fn comment_cancel_sends_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Song");
    s.click("menuitem", "Comment\u{2026}");
    s.cx.simulate_input("x");
    s.click("button", "Cancel");
    assert!(s.edits().is_empty());
    assert_eq!(s.sheet(), None);
    assert!(s.model(|d| d.comment_draft().is_none()));
}

fn open_slot(s: &mut Setup, name: &str) {
    s.right_click_row(name);
    s.click("menuitem", "Keyboard Slot\u{2026}");
    assert_eq!(s.sheet().as_deref(), Some(key_slot::TITLE));
}

#[gpui::test]
fn key_slot_saves_option_a(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    open_slot(&mut s, "Song");
    assert!(s.find("textfield", key_slot::KEY_PLACEHOLDER).is_some());
    s.cx.simulate_input("a");
    s.click("checkbox", "\u{2325}");
    s.click("button", "Save");
    assert_eq!(s.edits(), [set_slot(3, Some(("a", 4)))]);
    assert_eq!(s.sheet(), None);
}

#[gpui::test]
fn the_toggles_come_in_swifts_order(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    open_slot(&mut s, "Song");
    let labels: Vec<_> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "checkbox")
        .map(|e| e.label)
        .collect();
    assert_eq!(labels, ["\u{2303}", "\u{2325}", "\u{21E7}", "\u{2318}"]);
}

#[gpui::test]
fn a_clashing_slot_keeps_the_sheet_open(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    open_slot(&mut s, "Song");
    s.cx.simulate_input("s");
    s.click("checkbox", "\u{2318}");
    s.click("button", "Save");
    assert_eq!(s.sheet().as_deref(), Some(key_slot::TITLE));
    assert!(
        s.find("text", "\u{2318}S is the key of \u{201C}Save\u{201D}.")
            .is_some(),
        "{:#?}",
        s.elements()
    );
    assert!(s.edits().is_empty());
    s.click("checkbox", "\u{2318}");
    s.click("checkbox", "\u{2303}");
    s.click("button", "Save");
    assert_eq!(s.sheet(), None);
    assert_eq!(s.edits(), [set_slot(3, Some(("s", 2)))]);
}

#[gpui::test]
fn an_empty_key_clears_the_slot(cx: &mut TestAppContext) {
    let mut groove = seq(2, "Groove", false, 2);
    groove.keyboard_slot = Some(KeySlotRow {
        key: "g".into(),
        modifiers: 4,
    });
    let f = FakeSession::new(vec![
        seq(1, "Beat", false, 1),
        groove,
        seq(3, "Song", true, 0),
    ]);
    let mut s = setup(cx, f);
    open_slot(&mut s, "Groove");
    s.cx.simulate_keystrokes("secondary-a backspace");
    s.click("button", "Save");
    assert_eq!(s.edits(), [set_slot(2, None)]);
    assert_eq!(s.sheet(), None);
}

#[gpui::test]
fn return_and_escape_in_the_key_field_save_and_cancel(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    open_slot(&mut s, "Song");
    s.cx.simulate_input("q");
    s.cx.simulate_keystrokes("enter");
    s.cx.run_until_parked();
    assert_eq!(s.edits(), [set_slot(3, Some(("q", 0)))]);
    assert_eq!(s.sheet(), None);
    open_slot(&mut s, "Song");
    s.cx.simulate_input("j");
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert_eq!(s.edits().len(), 1);
    assert_eq!(s.sheet(), None);
    assert!(s.model(|d| d.slot_draft().is_none()));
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
fn under_the_channel_the_sheets_open_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.cx.update(|_, cx| vizdaw_gpui::control::pump(&NoCalls, cx));
    s.right_click_row("Song");
    s.click("menuitem", "Comment\u{2026}");
    assert_eq!(s.sheet(), None);
    assert_eq!(
        s.status().as_deref(),
        Some(sequence_comment::COMMENT_ON_CHANNEL)
    );
    s.right_click_row("Song");
    s.click("menuitem", "Keyboard Slot\u{2026}");
    assert_eq!(s.sheet(), None);
    assert_eq!(s.status().as_deref(), Some(key_slot::SLOT_ON_CHANNEL));
    assert!(s.edits().is_empty());
    assert!(s.model(|d| d.comment_draft().is_none() && d.slot_draft().is_none()));
}

#[gpui::test]
fn dragging_a_row_reorders_its_section_only(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.drag_row("Groove", "Beat", false);
    assert_eq!(
        s.list(),
        [
            row("header", "Top-level"),
            row("row", "Song"),
            row("header", "Used as reference"),
            row("row", "Groove"),
            row("row", "Beat"),
        ]
    );
    assert_eq!(s.order(), [2, 1, 3]);
    // The drag neither chose the row nor began a rename.
    assert_eq!(s.selected_row().as_deref(), Some("Song"));
    assert!(s.find("textfield", "Name").is_none());
}

#[gpui::test]
fn a_drop_on_the_lower_half_of_the_last_row_moves_to_the_end(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.update_model(|d| d.update_layout(|l| l.sequence_order = vec![2, 1, 3]));
    // Groove, Beat: Groove dropped under Beat goes last.
    s.drag_row("Groove", "Beat", true);
    assert_eq!(s.order(), [1, 2, 3]);
    assert_eq!(s.list()[3..], [row("row", "Beat"), row("row", "Groove")]);
}

#[gpui::test]
fn a_drop_on_the_other_section_does_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    let before = s.order();
    s.drag_row("Song", "Beat", false);
    s.drag_row("Beat", "Song", true);
    assert_eq!(s.order(), before);
    assert!(s.edits().is_empty());
    assert_eq!(s.selected_row().as_deref(), Some("Song"));
}

#[gpui::test]
fn the_order_marks_the_document_layout_only(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.drag_row("Groove", "Beat", false);
    assert_eq!(s.order(), [2, 1, 3]);
    assert!(s.edits().is_empty());
}

#[gpui::test]
fn a_drop_on_the_lower_half_of_a_middle_row_lands_after_it(cx: &mut TestAppContext) {
    let f = FakeSession::new(vec![
        seq(1, "Alpha", false, 1),
        seq(2, "Bravo", false, 1),
        seq(3, "Charlie", false, 1),
        seq(4, "Song", true, 0),
    ]);
    let mut s = setup(cx, f);
    s.drag_row("Alpha", "Bravo", true);
    assert_eq!(
        s.list()[3..],
        [
            row("row", "Bravo"),
            row("row", "Alpha"),
            row("row", "Charlie")
        ]
    );
    assert!(s.edits().is_empty());
}

#[gpui::test]
fn a_first_answer_never_deletes_the_second_sequence_asked_about(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    for seq in [1, 2] {
        s.window
            .update(&mut s.cx, |v, window, cx| {
                v.delete_sequence(seq, window, cx)
            })
            .unwrap();
        s.cx.run_until_parked();
    }
    // The first question's answer names sequence 1, which is no longer
    // the one pending: nothing goes.
    s.cx.simulate_prompt_answer("Delete");
    s.cx.run_until_parked();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    // The second question deletes its own sequence.
    s.cx.simulate_prompt_answer("Delete");
    s.cx.run_until_parked();
    assert_eq!(s.edits(), [delete(2, true)]);
}

#[gpui::test]
fn a_pane_change_commits_the_sequence_rename(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.double_click_row("Beat");
    s.cx.simulate_keystrokes("secondary-a");
    s.cx.simulate_input("Kit");
    s.show_left(PaneView::Inspector);
    assert_eq!(s.edits(), [rename(1, "Kit")]);
    assert_eq!(s.model(|d| d.renaming_seq()), None);
    s.show_left(PaneView::Sequences);
    assert!(s.find("textfield", "Name").is_none());
    assert_eq!(s.edits().len(), 1);
}

#[gpui::test]
fn escape_closes_the_sequences_menus(cx: &mut TestAppContext) {
    let (mut s, core) = setup_core(cx, editor_fake());
    s.update_model(|d| {
        d.learn_target(vizdaw_ffi::events::AutomationTargetRow::StripFader { strip: 1 })
    });
    assert!(s.model(|d| d.learn.is_learning()));
    // The "+" menu.
    s.click("button", "New Sequence");
    assert!(!s.menu().is_empty());
    s.cx.simulate_keystrokes("escape");
    assert!(s.menu().is_empty(), "the + menu closed");
    assert_eq!(core.learn_cancels(), 0);
    assert!(s.model(|d| d.learn.is_learning()), "the learn still waits");
    // A row's menu.
    s.right_click_row("Groove");
    assert!(!s.menu().is_empty());
    s.cx.simulate_keystrokes("escape");
    assert!(s.menu().is_empty(), "the row menu closed");
    assert_eq!(core.learn_cancels(), 0);
    assert!(s.model(|d| d.learn.is_learning()));
    // The next one cancels the learn.
    s.cx.simulate_keystrokes("escape");
    assert_eq!(core.learn_cancels(), 1);
}

#[gpui::test]
fn a_pane_change_closes_the_row_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.right_click_row("Groove");
    assert!(!s.menu().is_empty());
    s.show_left(PaneView::Inspector);
    assert!(s.menu().is_empty());
    s.show_left(PaneView::Sequences);
    assert!(s.menu().is_empty(), "not back with the pane");
    // The "+" menu goes the same way.
    s.click("button", "New Sequence");
    assert!(!s.menu().is_empty());
    s.show_left(PaneView::Inspector);
    s.show_left(PaneView::Sequences);
    assert!(s.menu().is_empty());
}

#[gpui::test]
fn a_click_on_the_shown_sequence_keeps_the_back_trail(cx: &mut TestAppContext) {
    let mut s = setup(cx, editor_fake());
    s.update_model(|d| {
        d.choose(Some(3));
        d.open_reference(&reference_to_groove());
    });
    assert_eq!(s.model(|d| d.navigation().to_vec()), [3]);
    s.click_row("Groove");
    assert_eq!(s.model(|d| d.selected_seq()), Some(2));
    assert_eq!(s.model(|d| d.navigation().to_vec()), [3], "the trail stays");
    s.click_row("Beat");
    assert_eq!(s.model(|d| d.selected_seq()), Some(1));
    assert!(s.model(|d| d.navigation().is_empty()));
}
