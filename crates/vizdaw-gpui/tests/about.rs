//! VizDAW › About VizDAW: the alert with the version, with no project open.

use std::sync::Arc;

use gpui::{TestAppContext, VisualTestContext};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::FakeSession;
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
