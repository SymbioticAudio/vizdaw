//! VizDAW › About VizDAW: the alert with the version, with no project open.

use std::sync::Arc;

use gpui::{TestAppContext, VisualTestContext};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::FakeSession;
use vizdaw_gpui::AppState;
use vizdaw_gpui::alerts::{self, Showing};
use vizdaw_gpui::menus::action_for;

#[gpui::test]
fn about_shows_the_alert_with_the_version(cx: &mut TestAppContext) {
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|_| Ok(Arc::new(FakeSession::new(vec![])))),
    );
    let doc = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        vizdaw_gpui::new_document(cx).expect("a window")
    });
    let mut vcx = VisualTestContext::from_window(doc.into(), cx);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.dispatch_action(action_for("app.about"), cx));
    vcx.run_until_parked();
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "VizDAW 27.1.0".into(),
            vizdaw_app::about::TEXT.as_str().into()
        ))
    );
}

/// About is news no call or job raised: the control channel must never take
/// it as a call's or a Co-Producer job's failure.
#[gpui::test]
fn about_is_posted_as_a_notice(cx: &mut TestAppContext) {
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|_| Ok(Arc::new(FakeSession::new(vec![])))),
    );
    let doc = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        vizdaw_gpui::new_document(cx).expect("a window")
    });
    let mut vcx = VisualTestContext::from_window(doc.into(), cx);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.dispatch_action(action_for("app.about"), cx));
    vcx.run_until_parked();
    let shown: Vec<_> = vcx.update(|_, cx| {
        alerts::showing(cx)
            .into_iter()
            .filter_map(|(_, s)| match s {
                Showing::Alert(_, item) => Some(item),
                _ => None,
            })
            .collect()
    });
    let about = shown
        .iter()
        .find(|a| a.title == "VizDAW 27.1.0")
        .expect("About is showing");
    let notice = vcx.update(|_, cx| AppState::global(cx).read(cx).store.is_notice(about.id));
    assert!(notice, "About must be a notice, not a call's alert");
}
