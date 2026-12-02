//! Files dropped on the arrangement (README 122 and 260): the track under
//! the drop imports them, MIDI and audio alike, driven through GPUI's
//! external file drop on the test platform.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{
    ExternalPaths, FileDropEvent, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, JobRequest, demo_fake, lane_row};
use vizdaw_ffi::ImportTargetRow;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_gpui::DocumentWindow;
use vizdaw_gpui::registry::Element;

/// One bar of 4/4, in ticks: 160 points at the default zoom.
const BAR: i64 = 61_440;
const RULER: f32 = 22.;

fn events_block(start: i64, end: i64, ids: &[u64]) -> BlockRow {
    BlockRow {
        start,
        end,
        kind: BlockKind::Events,
        events: ids.to_vec(),
        label: None,
        ref_seq: None,
        muted: false,
    }
}

fn reference_block(start: i64, end: i64, name: &str) -> BlockRow {
    BlockRow {
        start,
        end,
        kind: BlockKind::Reference,
        events: vec![9],
        label: Some(name.into()),
        ref_seq: Some(1),
        muted: false,
    }
}

/// The demo with a reference to Beat on Groove (bar 2), a two-event block
/// on Chords (bar 1) and one far off to the right.
fn with_blocks() -> FakeSession {
    let f = demo_fake();
    f.set_blocks(3, 30, vec![reference_block(BAR, 2 * BAR, "Beat")]);
    f.set_blocks(
        3,
        31,
        vec![
            events_block(0, BAR, &[1, 2]),
            events_block(500 * BAR, 501 * BAR, &[3]),
        ],
    );
    f
}

struct Setup {
    fake: Arc<FakeSession>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

/// One demo window per fake, in order; the last window is the active one.
fn setup_all(cx: &mut TestAppContext, fakes: Vec<FakeSession>) -> Vec<Setup> {
    let fakes: Vec<Arc<FakeSession>> = fakes.into_iter().map(Arc::new).collect();
    let queue = Arc::new(Mutex::new(fakes.clone()));
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(queue.lock().unwrap().remove(0))),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
    });
    fakes
        .into_iter()
        .map(|fake| {
            let window = cx.update(|cx| vizdaw_gpui::new_demo(cx).expect("a demo window"));
            let vcx = VisualTestContext::from_window(window.into(), cx);
            vcx.run_until_parked();
            Setup {
                fake,
                window,
                cx: vcx,
            }
        })
        .collect()
}

fn setup(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    setup_all(cx, vec![fake]).remove(0)
}

impl Setup {
    fn canvas(&mut self) -> Element {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
            .into_iter()
            .find(|e| e.role == "group" && e.label == "Arrangement")
            .expect("the arrangement canvas")
    }

    /// A point `x` points into the canvas, `y` points below its top.
    fn at(&mut self, x: f32, y: f32) -> Point<Pixels> {
        let c = self.canvas().bounds.origin;
        point(c.x + px(x), c.y + px(y))
    }

    /// Drops `paths` at `at`: the drag enters, then is released.
    fn drop_files(&mut self, paths: &[PathBuf], at: Point<Pixels>) {
        let paths = ExternalPaths(paths.iter().cloned().collect());
        self.cx.simulate_event(FileDropEvent::Entered {
            position: at,
            paths,
        });
        self.cx
            .simulate_event(FileDropEvent::Submit { position: at });
        self.cx.run_until_parked();
    }

    fn jobs(&self) -> Vec<JobRequest> {
        self.fake
            .jobs_started()
            .into_iter()
            .map(|j| j.request)
            .collect()
    }
}

/// Real files in a fresh folder, by name.
fn files(names: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let paths = names
        .iter()
        .map(|n| {
            let p = dir.path().join(n);
            std::fs::write(&p, b"x").unwrap();
            p
        })
        .collect();
    (dir, paths)
}

fn s(p: &std::path::Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn target(lane: Option<u64>, tick: i64) -> Option<ImportTargetRow> {
    Some(ImportTargetRow { seq: 3, lane, tick })
}

#[gpui::test]
fn a_drop_imports_into_the_track_under_it(cx: &mut TestAppContext) {
    let mut w = setup(cx, with_blocks());
    let (_dir, f) = files(&["a.wav", "b.wav"]);
    let at = w.at(81., RULER + 70.);
    w.drop_files(&f[..1], at);
    assert_eq!(
        w.jobs(),
        vec![JobRequest::Import {
            paths: vec![s(&f[0])],
            target: target(Some(31), 30_720),
        }]
    );
    let below = w.at(81., RULER + 200.);
    w.drop_files(&f, below);
    let jobs = w.jobs();
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        jobs[1],
        JobRequest::Import {
            paths: vec![s(&f[0]), s(&f[1])],
            target: target(None, 30_720),
        }
    );
}

#[gpui::test]
fn midi_and_audio_dropped_together_both_import(cx: &mut TestAppContext) {
    let mut w = setup(cx, with_blocks());
    let (_dir, f) = files(&["a.mid", "b.wav"]);
    let at = w.at(81., RULER + 70.);
    w.drop_files(&f, at);
    let jobs = w.jobs();
    assert_eq!(jobs.len(), 2, "{jobs:#?}");
    let JobRequest::ImportMidi(req) = &jobs[0] else {
        panic!("first the MIDI import: {jobs:#?}");
    };
    assert_eq!(req.path, s(&f[0]));
    assert_eq!((req.seq, req.lane, req.tick), (3, Some(31), 30_720));
    assert!(!req.new_project);
    assert_eq!(
        jobs[1],
        JobRequest::Import {
            paths: vec![s(&f[1])],
            target: target(Some(31), 30_720),
        }
    );
}

#[gpui::test]
fn a_drop_on_a_scrolled_view_keeps_the_ruler_a_ruler(cx: &mut TestAppContext) {
    let fake = with_blocks();
    let mut lanes = fake.lanes_of(3);
    lanes.extend((100..130).map(|id| lane_row(id, "More", false)));
    fake.set_lanes(3, lanes);
    let mut w = setup(cx, fake);
    let (_dir, f) = files(&["a.wav"]);
    // Two rows up: row 2 (lane 100) is at the top of the body.
    let wheel = w.at(81., RULER + 10.);
    w.cx.simulate_event(ScrollEvent {
        position: wheel,
        delta: ScrollDelta::Pixels(point(px(0.), px(-96.))),
        ..Default::default()
    });
    w.cx.run_until_parked();
    let at = w.at(81., RULER + 10.);
    w.drop_files(&f, at);
    assert_eq!(
        w.jobs(),
        vec![JobRequest::Import {
            paths: vec![s(&f[0])],
            target: target(Some(100), 30_720),
        }]
    );
    // The ruler counts as below the tracks (new tracks), though the offset
    // would put row 1 under it.
    let ruler = w.at(81., 5.);
    w.drop_files(&f, ruler);
    let jobs = w.jobs();
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        jobs[1],
        JobRequest::Import {
            paths: vec![s(&f[0])],
            target: target(None, 30_720),
        }
    );
}

#[gpui::test]
fn a_drop_on_the_ruler_makes_new_tracks(cx: &mut TestAppContext) {
    let mut w = setup(cx, with_blocks());
    let (_dir, f) = files(&["a.wav"]);
    let at = w.at(81., 5.);
    w.drop_files(&f, at);
    assert_eq!(
        w.jobs(),
        vec![JobRequest::Import {
            paths: vec![s(&f[0])],
            target: target(None, 30_720),
        }]
    );
}

#[gpui::test]
fn a_folder_or_a_missing_file_imports_nothing(cx: &mut TestAppContext) {
    let mut w = setup(cx, with_blocks());
    let dir = tempfile::tempdir().unwrap();
    let at = w.at(81., RULER + 70.);
    w.drop_files(&[dir.path().to_path_buf(), dir.path().join("gone.wav")], at);
    assert!(w.jobs().is_empty());
    assert!(!w.cx.has_pending_prompt(), "no alert");
}

#[gpui::test]
fn a_drop_acts_on_its_own_window(cx: &mut TestAppContext) {
    let mut both = setup_all(cx, vec![with_blocks(), with_blocks()]);
    // B was opened last, so it is the active window.
    let b = both.pop().unwrap();
    let mut a = both.pop().unwrap();
    let (_dir, f) = files(&["a.wav"]);
    let at = a.at(81., RULER + 70.);
    a.drop_files(&f, at);
    assert_eq!(a.jobs().len(), 1);
    assert!(b.jobs().is_empty());
}
