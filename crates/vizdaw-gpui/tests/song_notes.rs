//! Window › Song Notes in GPUI (slice 10j Task 2): the menu opens the
//! notes file through the app's opener, off the UI thread; no app taking it
//! is the window's alert; a refused file is the alert and opens nothing;
//! the item acts on the key window's document.

use std::sync::Arc;

use gpui::{App, Entity, TestAppContext, VisualTestContext};
use vizdaw_app::DocumentStore;
use vizdaw_app::song_notes::FakeNotesOpener;
use vizdaw_app::testing::{FakeCore, FakeSession, media_fake};
use vizdaw_ffi::VizError;
use vizdaw_gpui::AppState;
use vizdaw_gpui::menus::RunCommand;
use vizdaw_gpui::song_notes::NotesOpenerGlobal;

const PATH: &str = "/tmp/Song.vizdaw/Notes.md";

struct Setup {
    fake: Arc<FakeSession>,
    opener: Arc<FakeNotesOpener>,
    app: Entity<AppState>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext, answer: bool) -> Setup {
    let fake = Arc::new(media_fake());
    let core = Arc::new(FakeCore::new());
    core.hand_out("new_demo", fake.clone());
    let store = DocumentStore::with_core(core);
    let opener = Arc::new(FakeNotesOpener::new(answer));
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        cx.set_global(NotesOpenerGlobal(opener.clone()));
        (app, vizdaw_gpui::new_demo(cx).expect("a window"))
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    leave_offline(&mut vcx);
    Setup {
        fake,
        opener,
        app,
        cx: vcx,
    }
}

/// The pool's offline item shows the Relink sheet at open: Esc is Leave
/// Offline, so the menu reaches the window.
fn leave_offline(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
}

impl Setup {
    fn song_notes(&mut self) {
        self.cx
            .dispatch_action(RunCommand::new("window.song_notes"));
        self.cx.run_until_parked();
    }

    /// The titles and messages of the alerts showing or waiting.
    fn alerts(&mut self) -> Vec<(String, String)> {
        let waiting: Vec<(String, String)> = self.app.read_with(&self.cx, |a, _| {
            a.store
                .alerts()
                .map(|(_, a)| (a.title.clone(), a.message.clone()))
                .collect()
        });
        let shown = self.cx.update(|_, cx: &mut App| {
            vizdaw_gpui::alerts::showing(cx)
                .into_iter()
                .filter_map(|(_, s)| match s {
                    vizdaw_gpui::alerts::Showing::Alert(_, a) => Some((a.title, a.message)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        [waiting, shown].concat()
    }
}

#[gpui::test]
fn the_menu_item_opens_the_notes(cx: &mut TestAppContext) {
    let mut s = setup(cx, true);
    s.song_notes();
    assert_eq!(s.opener.opened(), [PATH]);
    assert!(s.alerts().is_empty(), "{:?}", s.alerts());
    let reads = s.fake.calls().iter().filter(|c| *c == "notes_path").count();
    assert_eq!(reads, 1);
}

#[gpui::test]
fn no_app_is_the_windows_alert(cx: &mut TestAppContext) {
    let mut s = setup(cx, false);
    s.song_notes();
    assert_eq!(s.opener.opened(), [PATH]);
    assert_eq!(
        s.alerts(),
        [(
            "Song Notes".to_owned(),
            "No app opened Notes.md. It is at /tmp/Song.vizdaw/Notes.md.".to_owned()
        )]
    );
}

#[gpui::test]
fn a_refused_file_is_the_alert_and_opens_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, true);
    s.fake.set_notes_path(Err(VizError::Model {
        message: "Notes.md is not a plain file, so Co-Producer leaves it alone.".into(),
    }));
    s.song_notes();
    assert!(s.opener.opened().is_empty());
    assert_eq!(
        s.alerts(),
        [(
            "Song Notes".to_owned(),
            "Song notes could not be opened: Notes.md is not a plain file, so Co-Producer leaves it alone."
                .to_owned()
        )]
    );
}

#[gpui::test]
fn song_notes_acts_on_the_key_windows_document(cx: &mut TestAppContext) {
    let a = Arc::new(media_fake());
    let b = Arc::new(media_fake());
    b.set_notes_path(Ok("/tmp/Other.vizdaw/Notes.md".into()));
    let core = Arc::new(FakeCore::new());
    core.hand_out("new_demo", a.clone());
    core.hand_out("new_demo", b.clone());
    let store = DocumentStore::with_core(core);
    let opener = Arc::new(FakeNotesOpener::new(true));
    let (wa, wb) = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        cx.set_global(NotesOpenerGlobal(opener.clone()));
        let wa = vizdaw_gpui::new_demo(cx).expect("window A");
        let wb = vizdaw_gpui::new_demo(cx).expect("window B");
        (wa, wb)
    });
    cx.run_until_parked();
    let _ = wa;
    // B opened last, so it is the key window.
    let mut vb = VisualTestContext::from_window(wb.into(), cx);
    vb.run_until_parked();
    leave_offline(&mut vb);
    vb.dispatch_action(RunCommand::new("window.song_notes"));
    vb.run_until_parked();
    let reads = |f: &FakeSession| f.calls().iter().filter(|c| *c == "notes_path").count();
    assert_eq!((reads(&a), reads(&b)), (0, 1));
    assert_eq!(opener.opened(), ["/tmp/Other.vizdaw/Notes.md"]);
}
