//! The launch rescues the recordings of untitled projects that were not
//! closed and tells what it did (slice 10r Task 2), over a fake core: the
//! real call would look in this user's temporary folder.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use core_control::ControlError;
use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use gpui::TestAppContext;
use serde_json::{Value, json};
use vizdaw_app::testing::{FakeCore, FakeSession, demo_fake};
use vizdaw_app::{DocumentStore, Prefs};
use vizdaw_ffi::VizError;
use vizdaw_ffi::rescue::RescuedRecordingsRow;
use vizdaw_gpui::AppState;
use vizdaw_gpui::alerts::{Showing, dialogs, showing};
use vizdaw_gpui::control::{self, CallSource};
use vizdaw_gpui::sheet_host::AskDialog;

const CALL: &str = "recover_untitled_recordings";
const TITLE: &str = "Recovered Recordings";
const LINE: &str = "1 recording from an untitled project that was not closed was moved to \
                    \u{201C}/x/Recovered Recordings\u{201D}: Untitled/Audio 1 1.caf.";
const FOLDER: &str = "/x/Recovered Recordings/Untitled";
const SHOW: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else {
    "Show in Files"
};

type Revealed = Rc<RefCell<Vec<PathBuf>>>;

/// The app launched over `core` as the platform launches it (outside any
/// update of GPUI's), under the control channel when `channel`, with
/// nothing shown in the file manager. What `show` was asked to reveal, and
/// the document windows there when the launch returned, before anything
/// in the background ran.
fn launch(core: &Arc<FakeCore>, channel: bool, cx: &mut TestAppContext) -> (Revealed, usize) {
    let store = DocumentStore::with_core(core.clone());
    let revealed = Revealed::default();
    let seen = revealed.clone();
    let windows = {
        let cx = &mut *cx.app.borrow_mut();
        let state = vizdaw_gpui::install(store, cx);
        vizdaw_gpui::sheets::report::set_revealer(
            Rc::new(move |p, _| seen.borrow_mut().push(p.to_path_buf())),
            cx,
        );
        vizdaw_gpui::launch(&state, Prefs::in_memory(), false, &[], cx, |cx| {
            if channel {
                control::pump(&Calls::default(), cx);
            }
        })
        .expect("the first window");
        assert_eq!(core.call_count(CALL), 0, "the launch never waits for it");
        state.read(cx).document_windows().count()
    };
    cx.run_until_parked();
    (revealed, windows)
}

fn rescued(folder: Option<&str>) -> Arc<FakeCore> {
    let core = Arc::new(FakeCore::new());
    core.set_rescued(Some(RescuedRecordingsRow {
        line: LINE.into(),
        folder: folder.map(str::to_owned),
        songs: vec![],
    }));
    core
}

fn shown(cx: &mut TestAppContext) -> Vec<Showing> {
    cx.update(|cx| showing(cx).into_iter().map(|(_, s)| s).collect())
}

/// The store's waiting alert, as (title, message).
fn waiting(cx: &mut TestAppContext) -> Option<(String, String)> {
    cx.update(|cx| {
        let s = AppState::global(cx).read(cx);
        s.store
            .alert()
            .map(|a| (a.title.clone(), a.message.clone()))
    })
}

fn document_windows(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| AppState::global(cx).read(cx).document_windows().count())
}

fn told() -> (String, String) {
    (TITLE.into(), LINE.into())
}

#[gpui::test]
fn a_launch_asks_the_core_once(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    let (_, windows) = launch(&core, false, cx);
    assert_eq!(windows, 1, "the window was there first");
    assert_eq!(core.call_count(CALL), 1, "{:?}", core.calls());
    assert_eq!(shown(cx), []);
    assert_eq!(waiting(cx), None);
    assert!(!cx.has_pending_prompt());
    // A second project's window asks nothing again.
    cx.update(vizdaw_gpui::new_document).expect("a window");
    cx.run_until_parked();
    assert_eq!(core.call_count(CALL), 1, "{:?}", core.calls());
}

#[gpui::test]
fn rescued_recordings_are_told_on_the_window(cx: &mut TestAppContext) {
    let core = rescued(Some(FOLDER));
    let (revealed, _) = launch(&core, false, cx);
    assert_eq!(shown(cx), [Showing::Asked(TITLE.into())]);
    assert_eq!(cx.pending_prompt(), Some(told()));
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
    assert_eq!(shown(cx), []);
    assert!(!cx.has_pending_prompt());
    assert_eq!(waiting(cx), None, "told once");
    assert_eq!(*revealed.borrow(), Vec::<PathBuf>::new());
}

#[gpui::test]
fn show_in_finder_reveals_the_folder(cx: &mut TestAppContext) {
    let core = rescued(Some(FOLDER));
    let (revealed, _) = launch(&core, false, cx);
    cx.simulate_prompt_answer(SHOW);
    cx.run_until_parked();
    assert_eq!(*revealed.borrow(), [PathBuf::from(FOLDER)]);
    assert_eq!(shown(cx), []);
    assert_eq!(waiting(cx), None);
}

const SONG: &str = "/x/VizDAW/Recovered Song.vizdaw";
const SONG_LINE: &str = "1 song that was never saved was recovered: \
                         \u{201C}/x/VizDAW/Recovered Song.vizdaw\u{201D}.";

/// A never-saved song the core recovered: the message offers to open it.
#[gpui::test]
fn a_recovered_song_can_be_opened_or_shown(cx: &mut TestAppContext) {
    for (answer, opens, shows) in [("Open Song", 1, 0), ("Later", 0, 0), (SHOW, 0, 1)] {
        let core = Arc::new(FakeCore::new());
        core.set_rescued(Some(RescuedRecordingsRow {
            line: SONG_LINE.into(),
            folder: None,
            songs: vec![SONG.into()],
        }));
        let (revealed, _) = launch(&core, false, cx);
        assert_eq!(
            cx.pending_prompt(),
            Some(("Recovered Song".into(), SONG_LINE.into()))
        );
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
        let opened = core.calls().iter().filter(|c| c.contains(SONG)).count();
        assert_eq!(opened.min(1), opens, "{answer}: {:?}", core.calls());
        assert_eq!(revealed.borrow().len(), shows, "{answer}");
        assert_eq!(waiting(cx), None, "{answer}: told once");
        cx.update(|cx| {
            for w in cx.windows() {
                let _ = w.update(cx, |_, w, _| w.remove_window());
            }
        });
        cx.run_until_parked();
    }
}

#[gpui::test]
fn the_message_survives_its_window(cx: &mut TestAppContext) {
    let core = rescued(Some(FOLDER));
    // As off macOS: the prompt is the window's own, and goes with it.
    cx.update(vizdaw_gpui::sheet_host::use_sheet_prompts);
    let (revealed, _) = launch(&core, false, cx);
    assert_eq!(shown(cx), [Showing::Asked(TITLE.into())]);
    let asking = cx.update(|cx| showing(cx)[0].0);
    asking
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(document_windows(cx), 0);
    let now = shown(cx);
    assert!(
        matches!(&now[..], [Showing::Alert(None, a)] if (a.title.as_str(), a.message.as_str()) == (TITLE, LINE)),
        "{now:?}"
    );
    // With no window left it has a window of its own.
    let dialog = cx.update(|cx| dialogs(cx))[0]
        .downcast::<AskDialog>()
        .unwrap();
    let ask = dialog.read_with(cx, |d, _| d.ask().clone()).unwrap();
    assert_eq!(
        (ask.message.as_str(), ask.detail.as_deref()),
        (TITLE, Some(LINE))
    );
    assert_eq!(*revealed.borrow(), Vec::<PathBuf>::new());
}

#[gpui::test]
fn a_rescue_that_moved_nothing_is_told_too(cx: &mut TestAppContext) {
    let core = rescued(None);
    let (revealed, _) = launch(&core, false, cx);
    let now = shown(cx);
    assert!(
        matches!(&now[..], [Showing::Alert(None, a)] if (a.title.as_str(), a.message.as_str()) == (TITLE, LINE)),
        "{now:?}"
    );
    // An alert has OK and nothing else.
    assert_eq!(cx.pending_prompt(), Some(told()));
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
    assert_eq!(shown(cx), []);
    assert_eq!(waiting(cx), None);
    assert_eq!(*revealed.borrow(), Vec::<PathBuf>::new());
}

#[gpui::test]
fn a_refused_rescue_never_stops_the_launch(cx: &mut TestAppContext) {
    let core = rescued(Some(FOLDER));
    core.fail_next(
        CALL,
        VizError::Internal {
            message: "a panic in the core".into(),
        },
    );
    launch(&core, false, cx);
    assert_eq!(core.call_count(CALL), 1, "{:?}", core.calls());
    assert_eq!(document_windows(cx), 1);
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(shown(cx), []);
    assert_eq!(waiting(cx), None);
    assert!(!cx.has_pending_prompt());
}

/// The control channel's calls: one to run, and its answer.
#[derive(Default)]
struct Calls {
    next: RefCell<Option<Call>>,
    reply: RefCell<Option<Result<Value, ControlError>>>,
}

impl CallSource for Calls {
    fn next_call(&self) -> Option<Call> {
        self.next.borrow_mut().take()
    }
    fn reply(&self, _: u64, outcome: Result<Value, ControlError>) -> bool {
        *self.reply.borrow_mut() = Some(outcome);
        true
    }
    fn extend(&self, _: u64, _: Duration) -> bool {
        true
    }
    fn is_waiting(&self, _: u64) -> bool {
        true
    }
}

fn run(cx: &mut TestAppContext, id: &str) -> Result<Value, ControlError> {
    let params = json!({"id": id, "params": {}});
    let raw = RawRequest {
        id: RequestId::Num(1),
        cmd: "command.run".into(),
        params: params.as_object().unwrap().clone(),
    };
    let calls = Calls::default();
    *calls.next.borrow_mut() = Some(Call {
        token: 1,
        command: core_control::validate(&raw).expect("a valid request"),
        conn: 1,
        audit_token: None,
    });
    cx.update(|cx| control::pump(&calls, cx));
    cx.run_until_parked();
    calls.reply.take().expect("an answer")
}

#[gpui::test]
fn under_the_channel_it_is_an_alert_to_report(cx: &mut TestAppContext) {
    let core = rescued(Some(FOLDER));
    launch(&core, true, cx);
    assert_eq!(shown(cx), []);
    assert!(!cx.has_pending_prompt());
    assert_eq!(waiting(cx), Some(told()));
    // A notice: no job or call takes it for its own answer.
    let notice = cx.update(|cx| {
        let s = AppState::global(cx).read(cx);
        s.store.alert().is_some_and(|a| s.store.is_notice(a.id))
    });
    assert!(notice);
}

/// The message stays at the front of the store's alerts under the channel,
/// where nobody closes it: a later command's own failure is still its
/// answer, and the message is not taken for it.
#[gpui::test]
fn the_waiting_message_hides_no_failure_from_the_channel(cx: &mut TestAppContext) {
    let core = rescued(Some(FOLDER));
    let song: Arc<FakeSession> = Arc::new(demo_fake());
    core.hand_out("new_empty", song.clone());
    launch(&core, true, cx);
    assert_eq!(waiting(cx), Some(told()));
    song.set_loop_error(Some(VizError::Engine {
        message: "the engine is gone".into(),
    }));
    let e = run(cx, "transport.loop").expect_err("the loop failed");
    assert_eq!(e.message, "the engine is gone");
    core.fail_next(
        "new_demo",
        VizError::Io {
            message: "no demo today".into(),
        },
    );
    let e = run(cx, "file.create_demo").expect_err("no demo");
    assert!(e.message.ends_with("no demo today"), "{e:?}");
    assert_eq!(waiting(cx), Some(told()), "still there to report");
    // A song not made with no alert of its own (review M-3): its own
    // words, and nothing older is taken for them.
    core.fail_next(
        "new_demo",
        VizError::Io {
            message: "no demo today".into(),
        },
    );
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            s.store
                .post_alert(vizdaw_app::AlertItem::new("Earlier", "older"))
        })
    });
    let e = run(cx, "file.create_demo").expect_err("no demo");
    assert!(e.message.ends_with("no demo today"), "{e:?}");
    let left: Vec<String> = cx.update(|cx| {
        let s = AppState::global(cx).read(cx);
        s.store.alerts().map(|(_, a)| a.title.clone()).collect()
    });
    assert_eq!(left, [TITLE, "Earlier"]);
    // And a command that works is not refused for it.
    run(cx, "track.new_midi").expect("it ran");
    assert_eq!(waiting(cx), Some(told()));
}
