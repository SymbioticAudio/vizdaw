//! A `ui.drag` that fails part-way, in a window of the test's own (no
//! view of the app's closes its window under a drag).

use std::sync::Arc;

use gpui::{
    AppContext, Context, Empty, InteractiveElement, IntoElement, Render,
    StatefulInteractiveElement, Styled, TestAppContext, Window, div,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, demo_fake};

use super::*;

/// A press opens an edit gesture on `doc`; the row drag its first moves
/// start closes the window.
struct Closes {
    doc: DocId,
}

impl Render for Closes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("closes")
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let doc = this.doc;
                    AppState::global(cx).update(cx, |s, _| {
                        s.store
                            .with_document(doc, |d, _| d.begin_gesture("Stroke", vec![]));
                    });
                }),
            )
            .on_drag((), |_, _, window, cx| {
                window.remove_window();
                cx.new(|_| Empty)
            })
    }
}

/// The demo `fake` open, and a [`Closes`] window of its document.
fn setup(cx: &mut TestAppContext, fake: &Arc<FakeSession>) -> (DocId, AnyWindowHandle) {
    let shared = fake.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    let doc = cx.update(|cx| {
        crate::install(store, cx);
        let h = crate::new_demo(cx).expect("a demo window");
        h.read(cx).unwrap().doc()
    });
    let handle: AnyWindowHandle = cx.add_window(|_, _| Closes { doc }).into();
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            let token = s.new_token();
            s.add_window(doc, token, handle, WindowKind::Other);
        });
    });
    cx.run_until_parked();
    (doc, handle)
}

fn drag_across(handle: AnyWindowHandle, cx: &mut App) -> Result<Value, ControlError> {
    let from = Pointer::Point { x: 20., y: 20. };
    let to = Pointer::Point { x: 120., y: 20. };
    let none = keys::Modifiers::default();
    drag(handle, &SharedRegistry::default(), &from, &to, 16, none, cx)
}

#[gpui::test]
fn a_drag_whose_window_closes_leaves_nothing_open(cx: &mut TestAppContext) {
    let fake = Arc::new(demo_fake());
    let (doc, handle) = setup(cx, &fake);
    fake.clear_calls();
    cx.update(|cx| {
        let e = drag_across(handle, cx).unwrap_err();
        assert_eq!(e.code, ErrorCode::NoWindow);
        // Already when the call is answered.
        let app = AppState::global(cx);
        assert!(!app.read(cx).store.document(doc).unwrap().gesture_open());
        assert!(!cx.has_active_drag(), "no row is left in hand");
        assert!(!is_channel_click());
    });
    let calls = fake.calls();
    assert!(calls.iter().any(|c| c == "begin_edit(Stroke)"), "{calls:?}");
    assert!(calls.iter().any(|c| c == "abort_edit"), "{calls:?}");
    assert!(!calls.iter().any(|c| c == "end_edit"), "{calls:?}");
    assert!(!fake.edit_is_open());
}

/// A gesture the drag did not open (another window's stroke) is not its
/// to cancel.
#[gpui::test]
fn a_failed_drag_leaves_an_earlier_gesture_alone(cx: &mut TestAppContext) {
    let fake = Arc::new(demo_fake());
    let (doc, handle) = setup(cx, &fake);
    cx.update(|cx| {
        let app = AppState::global(cx);
        app.update(cx, |s, _| {
            s.store
                .with_document(doc, |d, _| assert!(d.begin_gesture("Earlier", vec![])));
        });
        let e = drag_across(handle, cx).unwrap_err();
        assert_eq!(e.code, ErrorCode::NoWindow);
        assert!(app.read(cx).store.document(doc).unwrap().gesture_open());
    });
}
