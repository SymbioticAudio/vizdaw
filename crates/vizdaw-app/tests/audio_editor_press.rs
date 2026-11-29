//! The Audio Editor's drags (slice 10f Task 5): Swift
//! `T/AudioEditorViewTests.swift:63-147` ported by name, plus the gesture
//! serial guard (Review Focus 1), the row at the press (Review Focus 2),
//! ⌥-click, the readouts and the shape menu (`E/RegionDrawing.swift:
//! 290-309`).
//!
//! The canvas is 644 × 218, so the wave rect is (44, 18, 600, 200), after
//! `audio_editor_sync(600.)` on region 71 (`T/AudioEditorViewTests.swift:
//! 13-25`).

use std::sync::Arc;

use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{Point, Rect};
use vizdaw_app::audio_editor::geometry::{self, wave_rect};
use vizdaw_app::audio_editor::handles::{self, RegionHandle};
use vizdaw_app::audio_editor::{AudioEditorEntry, AudioHandle, AudioPress};
use vizdaw_app::editor::{GESTURE_OPEN, PaneSide, PaneView};
use vizdaw_app::testing::{AudioFakeOptions, FakeSession, audio_fake_with};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand};
use vizdaw_ffi::events::{EventRow, FadeRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;

fn wave() -> Rect {
    wave_rect(Rect {
        x: 0.,
        y: 0.,
        width: 644.,
        height: 218.,
    })
}

fn select(m: &mut DocumentModel, events: &[u64]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![],
        events: events.to_vec(),
    });
}

/// The bottom pane on the Audio Editor, `select` selected and synced at
/// 600 points, the calls so far forgotten (Swift `audioCanvas`).
fn make_on(o: AudioFakeOptions, select_ids: &[u64]) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(audio_fake_with(o));
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| {
        let main = l.views.main;
        l.views
            .set_pane(
                PaneSide::Bottom,
                Some(PaneView::AudioEditor),
                Some(true),
                None,
                main,
            )
            .unwrap();
    });
    select(&mut m, select_ids);
    m.audio_editor_sync(600.);
    f.clear_calls();
    (f, m)
}

fn make_with(o: AudioFakeOptions) -> (Arc<FakeSession>, DocumentModel) {
    make_on(o, &[71])
}

fn make() -> (Arc<FakeSession>, DocumentModel) {
    make_with(AudioFakeOptions::default())
}

fn row(m: &DocumentModel) -> EventRow {
    m.edited_region().expect("an edited region").row
}

/// The centre of `h`'s drawn rect for the edited region.
fn centre(h: AudioHandle, m: &DocumentModel) -> Point {
    let r = row(m);
    let rect = geometry::drawn(&r, &m.audio_axis(), wave())
        .into_iter()
        .find(|(d, _)| *d == h)
        .expect("the handle is drawn")
        .1;
    Point {
        x: rect.x + rect.width / 2.,
        y: rect.y + rect.height / 2.,
    }
}

fn at(p: Point, dx: f32, dy: f32) -> Point {
    Point {
        x: p.x + dx,
        y: p.y + dy,
    }
}

fn press(m: &mut DocumentModel, p: Point) -> AudioPress {
    m.audio_press(p, wave(), false).expect("a handle is hit")
}

fn audio(edit: AudioEdit) -> EditCommand {
    EditCommand::Audio { edit }
}

fn gain(event: u64, db: f32) -> EditCommand {
    audio(AudioEdit::SetGain { event, gain_db: db })
}

fn count(f: &FakeSession, call: &str) -> usize {
    f.calls().iter().filter(|c| *c == call).count()
}

fn begins(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("begin_edit"))
        .collect()
}

fn busy() -> VizError {
    VizError::Busy {
        message: "busy".into(),
    }
}

/// Bumps the snapshot through `idle`, lane (3, 30)'s revision with it.
fn next_snapshot_on_idle(f: &FakeSession, m: &mut DocumentModel) {
    let mut s = f.snap();
    s.version += 1;
    for r in &mut s.lane_revs {
        if (r.seq, r.lane) == (3, 30) {
            r.rev = s.version;
        }
    }
    f.set_idle(Some(s));
    m.idle();
}

// Ports of `T/AudioEditorViewTests.swift`.

#[test]
fn a_handle_drag_is_one_gesture() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    let mut d = press(&mut m, p);
    for step in 1..=4 {
        m.audio_drag(&mut d, at(p, 0., -(step as f32) * 5.), false);
    }
    m.audio_release(d, at(p, 0., -20.), false);
    assert_eq!(begins(&f), vec!["begin_edit(Region Gain)".to_string()]);
    assert_eq!(f.gesture_edits().last(), Some(&gain(71, 5.0)));
    assert_eq!(count(&f, "end_edit"), 1);
    assert!(m.gesture().is_none());
}

#[test]
fn a_press_whose_region_goes_ends_its_drag() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    // A press that never moved cancels nothing.
    let d = press(&mut m, p);
    select(&mut m, &[72]);
    assert!(m.audio_press_stale(&d));
    m.audio_cancel(d);
    assert_eq!(count(&f, "abort_edit"), 0);
    select(&mut m, &[71]);
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, 0., -10.), false);
    assert!(m.gesture().is_some());
    assert!(!m.audio_press_stale(&d));
    select(&mut m, &[72]);
    assert!(m.audio_press_stale(&d));
    m.audio_cancel(d.clone());
    assert!(m.gesture().is_none());
    assert_eq!(count(&f, "abort_edit"), 1);
    assert_eq!(count(&f, "end_edit"), 0);
    // A late mouse-up ends nothing.
    let calls = f.calls().len();
    m.audio_release(d, at(p, 0., -10.), false);
    assert_eq!(f.calls().len(), calls);
    assert_eq!(count(&f, "end_edit"), 0);
}

#[test]
fn a_trim_drag_past_the_file_start_clamps() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Start, &m);
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, -10., 0.), false);
    m.audio_drag(&mut d, at(p, -10_000., 0.), false);
    m.audio_release(d, at(p, -10_000., 0.), false);
    assert_eq!(
        begins(&f).first().map(String::as_str),
        Some("begin_edit(Trim Start)")
    );
    assert_eq!(
        f.gesture_edits().last(),
        Some(&audio(AudioEdit::Trim {
            event: 71,
            front_frames: -24_000,
            back_frames: 0,
        }))
    );
}

#[test]
fn a_trim_drag_snaps_to_a_zero_crossing() {
    let (f, mut m) = make();
    m.set_zero_crossings(true);
    f.set_crossing(Some(|_, _, _| 30_000));
    let p = centre(AudioHandle::Start, &m);
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, 10., 0.), false);
    m.audio_release(d, at(p, 10., 0.), false);
    assert_eq!(
        f.gesture_edits().last(),
        Some(&audio(AudioEdit::Trim {
            event: 71,
            front_frames: 6_000,
            back_frames: 0,
        }))
    );
    assert_eq!(f.crossing_calls().last().map(|c| c.0), Some(5));
}

#[test]
fn escape_cancels_the_drag() {
    let (f, mut m) = make();
    let before = row(&m).fade_in;
    let p = centre(AudioHandle::FadeIn, &m);
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, 40., 0.), false);
    assert_eq!(
        begins(&f).first().map(String::as_str),
        Some("begin_edit(Fade In)")
    );
    m.audio_cancel(d);
    assert_eq!(count(&f, "abort_edit"), 1);
    assert_eq!(count(&f, "end_edit"), 0);
    assert!(m.gesture().is_none());
    assert_eq!(row(&m).fade_in, before, "the start state is back");
}

// New in 10f.

/// Review Focus 1: a release or an Escape after the drag's gesture went
/// under it never touches the gesture another editor opened since, even
/// one whose final edit waits on Busy.
#[test]
fn a_late_release_never_ends_another_gesture() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, 0., -10.), false);
    assert!(m.gesture().is_some());
    // Cancelled from elsewhere; another editor opens its own.
    assert!(m.cancel_gesture());
    assert!(m.begin_gesture("Draw Controllers", vec![(3, 30)]));
    assert!(m.audio_press_stale(&d));
    let aborts = count(&f, "abort_edit");
    m.audio_release(d.clone(), at(p, 0., -20.), false);
    assert_eq!(count(&f, "end_edit"), 0);
    assert_eq!(
        m.gesture().map(|g| g.label.as_str()),
        Some("Draw Controllers")
    );
    m.audio_cancel(d.clone());
    assert_eq!(count(&f, "abort_edit"), aborts);
    assert_eq!(
        m.gesture().map(|g| g.label.as_str()),
        Some("Draw Controllers")
    );
    // The other gesture's release waits on Busy: still not the drag's.
    f.set_call_error("end_edit", Some(busy()));
    m.update_gesture(Some(gain(72, 1.0)));
    m.end_gesture(Some(gain(72, 1.0)));
    assert!(m.gesture().is_some_and(|g| g.finishing));
    m.audio_cancel(d.clone());
    m.audio_release(d, at(p, 0., -20.), false);
    // A prune on idle leaves it alone too.
    m.idle();
    assert_eq!(count(&f, "abort_edit"), aborts);
    assert_eq!(
        m.gesture().map(|g| g.label.as_str()),
        Some("Draw Controllers")
    );
    f.set_call_error("end_edit", None);
}

/// Review Focus 2: a gain edit made elsewhere between the press and the
/// first move does not turn into a revert: the target is from the row at
/// the press.
#[test]
fn a_drag_targets_the_row_at_its_press() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    let mut d = press(&mut m, p);
    let mut rows = m.lane_events(3, 30).to_vec();
    rows.iter_mut()
        .filter(|r| r.id == 71)
        .for_each(|r| r.gain_db = -6.0);
    f.set_events(3, 30, rows);
    next_snapshot_on_idle(&f, &mut m);
    assert_eq!(row(&m).gain_db, -6.0, "the snapshot took");
    assert!(!m.audio_press_stale(&d));
    m.audio_drag(&mut d, at(p, 0., -20.), false);
    assert_eq!(f.gesture_edits().last(), Some(&gain(71, 5.0)));
    m.audio_release(d, at(p, 0., -20.), false);
    assert_eq!(f.gesture_edits().last(), Some(&gain(71, 5.0)));
}

#[test]
fn option_click_resets_the_gain() {
    let (f, mut m) = make_with(AudioFakeOptions {
        gain_db: -3.0,
        ..Default::default()
    });
    let p = centre(AudioHandle::Gain, &m);
    let d = m.audio_press(p, wave(), false).unwrap();
    m.audio_release(d, p, false);
    assert!(f.edits().is_empty(), "without ⌥ a click sends nothing");
    let d = m.audio_press(p, wave(), true).unwrap();
    m.audio_release(d, p, false);
    assert_eq!(f.edits(), vec![gain(71, 0.0)]);
    assert!(begins(&f).is_empty());
}

#[test]
fn the_drag_readouts_name_the_value() {
    let (_f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    let mut d = press(&mut m, p);
    let text = m.audio_drag(&mut d, at(p, 0., -20.), false);
    assert_eq!(text.as_deref(), Some("+5.0 dB"));
    assert_eq!(text, Some(AudioEditorEntry::gain_text(5.0)));
    m.audio_cancel(d);

    let (_f, mut m) = make_with(AudioFakeOptions {
        fade_in: 2_400,
        overlap: Some(30_000),
        ..Default::default()
    });
    let r = row(&m);
    let p = centre(AudioHandle::Crossfade, &m);
    let mut d = press(&mut m, p);
    let text = m.audio_drag(&mut d, at(p, 20., 0.), false);
    let rect = geometry::region_rect(&r, &m.audio_axis(), wave());
    let want = handles::crossfade_readout(&r, 20., rect, 48_000);
    assert!(want.ends_with(" ms") && want != "50 ms", "{want}");
    assert_eq!(text, Some(want));
    // A trim answers no readout.
    m.audio_cancel(d);
    let p = centre(AudioHandle::End, &m);
    let mut d = press(&mut m, p);
    assert_eq!(m.audio_drag(&mut d, at(p, -20., 0.), false), None);
    m.audio_cancel(d);
}

fn titles(items: &[(String, bool, Option<EditCommand>)]) -> Vec<(&str, bool)> {
    items.iter().map(|(t, c, _)| (t.as_str(), *c)).collect()
}

/// A point inside the region's fade-in area, halfway down.
fn in_fade_in(m: &DocumentModel) -> Point {
    let rect = geometry::region_rect(&row(m), &m.audio_axis(), wave());
    Point {
        x: rect.x + 2.,
        y: rect.y + rect.height / 2.,
    }
}

#[test]
fn the_shape_menu_lists_four_shapes_and_remove_crossfade() {
    let (_f, m) = make_with(AudioFakeOptions {
        fade_in: 12_000,
        ..Default::default()
    });
    let (h, items) = m.audio_shape_menu(in_fade_in(&m), wave()).unwrap();
    assert_eq!(h, RegionHandle::FadeIn);
    assert_eq!(
        titles(&items),
        vec![
            ("Fade In: Linear", true),
            ("Fade In: Equal Power", false),
            ("Fade In: Exponential", false),
            ("Fade In: S-Curve", false),
        ]
    );
    // The current shape still lists, and sends nothing.
    assert_eq!(items[0].2, None);
    assert_eq!(
        items[1].2,
        Some(audio(AudioEdit::SetFades {
            event: 71,
            fade_in: FadeRow {
                length: 12_000,
                shape: FadeShapeRow::EqualPower,
            },
            fade_out: FadeRow {
                length: 0,
                shape: FadeShapeRow::Linear,
            },
        }))
    );
    // Outside the wave, or outside any fade, there is no menu.
    assert!(
        m.audio_shape_menu(Point { x: 10., y: 100. }, wave())
            .is_none()
    );
    let mid = centre(AudioHandle::Gain, &m);
    assert!(m.audio_shape_menu(at(mid, 0., 100.), wave()).is_none());

    let (_f, m) = make_with(AudioFakeOptions {
        fade_in: 12_000,
        overlap: Some(30_000),
        ..Default::default()
    });
    let (h, items) = m.audio_shape_menu(in_fade_in(&m), wave()).unwrap();
    assert_eq!(h, RegionHandle::Crossfade);
    assert_eq!(
        titles(&items),
        vec![
            ("Crossfade: Linear", true),
            ("Crossfade: Equal Power", false),
            ("Crossfade: Exponential", false),
            ("Crossfade: S-Curve", false),
            ("Remove Crossfade", false),
        ]
    );
    assert_eq!(
        items[3].2,
        Some(audio(AudioEdit::Crossfade {
            event: 71,
            length: CrossfadeLengthRow::Frames { frames: 12_000 },
            shape: FadeShapeRow::SCurve,
        }))
    );
    assert_eq!(
        items[4].2,
        Some(audio(AudioEdit::RemoveCrossfade { event: 71 }))
    );
    // No edited region, no menu.
    let (_f, m) = make_on(AudioFakeOptions::default(), &[]);
    assert!(
        m.audio_shape_menu(Point { x: 100., y: 100. }, wave())
            .is_none()
    );
}

#[test]
fn a_press_while_a_gesture_is_open_opens_nothing() {
    let (f, mut m) = make();
    assert!(m.begin_gesture("Draw Controllers", vec![(3, 30)]));
    let p = centre(AudioHandle::Gain, &m);
    let mut d = press(&mut m, p);
    assert_eq!(m.audio_drag(&mut d, at(p, 0., -20.), false), None);
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    assert!(f.gesture_edits().is_empty());
    assert!(f.edits().is_empty());
    // The press is dropped: later moves and the release send nothing.
    assert!(m.audio_press_stale(&d));
    m.audio_drag(&mut d, at(p, 0., -30.), false);
    m.audio_release(d, at(p, 0., -30.), false);
    assert!(f.gesture_edits().is_empty());
    assert_eq!(count(&f, "end_edit"), 0);
    assert_eq!(begins(&f), vec!["begin_edit(Draw Controllers)".to_string()]);
    assert_eq!(
        m.gesture().map(|g| g.label.as_str()),
        Some("Draw Controllers")
    );
}

/// Nothing is hit, or no region is edited: no press.
#[test]
fn a_press_off_the_handles_grabs_nothing() {
    let (_f, mut m) = make();
    assert!(
        m.audio_press(Point { x: 10., y: 100. }, wave(), false)
            .is_none()
    );
    let (_f, mut m) = make_on(AudioFakeOptions::default(), &[]);
    assert!(
        m.audio_press(Point { x: 300., y: 21. }, wave(), false)
            .is_none()
    );
}

/// Inside the dead zone nothing opens.
#[test]
fn a_move_inside_the_dead_zone_opens_nothing() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    let mut d = press(&mut m, p);
    assert_eq!(m.audio_drag(&mut d, at(p, 0., -3.), false), None);
    assert!(begins(&f).is_empty());
    m.audio_release(d, at(p, 0., -3.), false);
    assert!(f.calls().is_empty(), "{:?}", f.calls());
}

/// Prune: the region deselected, or deleted, while the drag is held ends
/// it on the next idle with no undo step; the view's press is then stale.
#[test]
fn a_prune_on_idle_ends_the_drag() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, 0., -10.), false);
    select(&mut m, &[]);
    m.idle();
    assert!(m.gesture().is_none());
    assert_eq!(count(&f, "abort_edit"), 1);
    assert!(m.audio_press_stale(&d));
    m.audio_release(d, at(p, 0., -10.), false);
    assert_eq!(count(&f, "end_edit"), 0);

    // Deleted: the region is gone from its track's rows.
    let (f, mut m) = make();
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, 0., -10.), false);
    let rows: Vec<EventRow> = m
        .lane_events(3, 30)
        .iter()
        .filter(|r| r.id != 71)
        .cloned()
        .collect();
    f.set_events(3, 30, rows);
    next_snapshot_on_idle(&f, &mut m);
    assert!(m.gesture().is_none());
    assert_eq!(count(&f, "abort_edit"), 1);
    assert_eq!(count(&f, "end_edit"), 0);

    // The pane switched away: also stale, and pruned.
    let (f, mut m) = make();
    let mut d = press(&mut m, p);
    m.audio_drag(&mut d, at(p, 0., -10.), false);
    m.update_layout(|l| {
        let main = l.views.main;
        l.views
            .set_pane(PaneSide::Bottom, None, Some(false), None, main)
            .unwrap();
    });
    assert!(m.audio_press_stale(&d));
    m.idle();
    assert!(m.gesture().is_none());
    assert_eq!(count(&f, "abort_edit"), 1);
}

/// A lost release: the next press ends the held drag first, with no undo
/// step, and starts its own.
#[test]
fn a_new_press_ends_a_held_drag() {
    let (f, mut m) = make();
    let p = centre(AudioHandle::Gain, &m);
    let mut held = press(&mut m, p);
    m.audio_drag(&mut held, at(p, 0., -10.), false);
    let mut d = press(&mut m, p);
    assert!(m.gesture().is_none());
    assert_eq!(count(&f, "abort_edit"), 1);
    assert!(m.audio_press_stale(&held));
    m.audio_drag(&mut d, at(p, 0., -20.), false);
    m.audio_release(held, at(p, 0., -10.), false);
    assert!(
        m.gesture().is_some(),
        "the old press's release ends nothing"
    );
    m.audio_release(d, at(p, 0., -20.), false);
    assert_eq!(count(&f, "end_edit"), 1);
    assert_eq!(f.gesture_edits().last(), Some(&gain(71, 5.0)));
    // A new press leaves another editor's gesture alone.
    assert!(m.begin_gesture("Draw Controllers", vec![(3, 30)]));
    let _ = press(&mut m, p);
    assert_eq!(
        m.gesture().map(|g| g.label.as_str()),
        Some("Draw Controllers")
    );
}

/// No pane leaks: two documents' drags each edit their own region.
#[test]
fn two_documents_keep_their_own_press() {
    let (fa, mut a) = make();
    let (fb, mut b) = make_on(AudioFakeOptions::default(), &[72]);
    let pa = centre(AudioHandle::Gain, &a);
    let pb = centre(AudioHandle::Gain, &b);
    let mut da = press(&mut a, pa);
    let mut db = press(&mut b, pb);
    a.audio_drag(&mut da, at(pa, 0., -20.), false);
    b.audio_drag(&mut db, at(pb, 0., -8.), false);
    b.audio_cancel(db);
    assert!(a.gesture().is_some());
    assert!(!a.audio_press_stale(&da));
    a.audio_release(da, at(pa, 0., -20.), false);
    assert_eq!(fa.gesture_edits(), vec![gain(71, 5.0)]);
    assert_eq!(fb.gesture_edits(), vec![gain(72, 2.0)]);
    assert_eq!(count(&fb, "end_edit"), 0);
}

/// Review Focus 3: a huge or non-finite move never panics.
#[test]
fn a_hostile_move_never_panics() {
    for h in [
        AudioHandle::Gain,
        AudioHandle::FadeIn,
        AudioHandle::FadeOut,
        AudioHandle::Start,
        AudioHandle::End,
    ] {
        let (_f, mut m) = make();
        let p = centre(h, &m);
        let mut d = press(&mut m, p);
        for v in [1e30_f32, -1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            m.audio_drag(&mut d, at(p, v, v), true);
        }
        m.audio_release(d, at(p, f32::NAN, f32::NAN), false);
        assert!(m.gesture().is_none());
    }
}
