//! Swift `RegionHandlesTests` (the hit test and the drag's target) and the
//! gesture cases of `RegionHandleViewTests`, played against the model: the
//! tool machine and the handle drag together.

mod support;

use std::sync::Arc;

use support::{FakeSession, edit_calls, region_out_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{MachineEvent, Modifiers, Point, Rect, ToolMachine};
use vizdaw_app::audio_editor::RegionHandle;
use vizdaw_app::audio_editor::handles;
use vizdaw_app::region_handles::{self, FadePick, HandleDrag, RegionHandleHit};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeRow, FadeShapeRow};
use vizdaw_ffi::selection::{SelectionRow, TickRange};

/// 160 points wide: 600 frames per point of a 96 000-frame region.
const BOX: Rect = Rect {
    x: 0.,
    y: 10.,
    width: 160.,
    height: 40.,
};

const LOOP: LaneRef = LaneRef { seq: 3, lane: 33 };
const NONE: Modifiers = Modifiers::NONE;

fn p(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn fade(length: i64, shape: FadeShapeRow) -> FadeRow {
    FadeRow { length, shape }
}

/// 2 s at 48 kHz with the given fades and gain.
fn region(fade_in: i64, fade_out: i64, gain: f32) -> EventRow {
    let mut r = EventRow::blank(4, 0, EventKindRow::AudioRegion);
    r.duration = 61_440;
    r.media = Some(7);
    r.frames = 96_000;
    r.gain_db = gain;
    r.fade_in = fade(fade_in, FadeShapeRow::Linear);
    r.fade_out = fade(fade_out, FadeShapeRow::EqualPower);
    r
}

fn set_gain(event: u64, gain_db: f32) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::SetGain { event, gain_db },
    }
}

// MARK: RegionHandlesTests

#[test]
fn handles_sit_at_the_fade_ends_and_the_top_edge() {
    let r = region(12_000, 24_000, 0.);
    let at = |x, y| handles::hit(p(x, y), &r, BOX);
    assert_eq!(handles::fade_in_x(&r, BOX), 20.);
    assert_eq!(handles::fade_out_x(&r, BOX), 120.);
    assert_eq!(at(20., 12.), Some(RegionHandle::FadeIn));
    assert_eq!(at(121., 13.), Some(RegionHandle::FadeOut));
    assert_eq!(at(70., 11.), Some(RegionHandle::Gain));
    assert_eq!(at(70., 30.), None, "the body is not a handle");
    let side = handles::SIZE;
    assert_eq!(
        handles::rects(&r, BOX),
        [
            (
                RegionHandle::FadeIn,
                Rect {
                    x: 16.5,
                    y: 10.,
                    width: side,
                    height: side
                }
            ),
            (
                RegionHandle::FadeOut,
                Rect {
                    x: 116.5,
                    y: 10.,
                    width: side,
                    height: side
                }
            ),
            (
                RegionHandle::Gain,
                Rect {
                    height: handles::BAND,
                    ..BOX
                }
            ),
        ]
    );
    // Two points of slack a side: the corner reaches 14.5, the band 8–16.
    assert_eq!(at(14.5, 18.), Some(RegionHandle::FadeIn));
    assert_eq!(at(14.4, 18.), None);
    assert_eq!(at(70., 8.), Some(RegionHandle::Gain));
    assert_eq!(at(70., 7.9), None);
    assert_eq!(at(70., 16.), None);
    // Too narrow or too low for handles.
    let narrow = Rect { width: 20., ..BOX };
    assert!(handles::rects(&r, narrow).is_empty());
    assert_eq!(handles::hit(p(1., 11.), &r, narrow), None);
    assert!(handles::rects(&r, Rect { height: 6.9, ..BOX }).is_empty());
    assert_eq!(handles::rects(&r, Rect { height: 7., ..BOX }).len(), 3);
    // No frames: the handles sit at the edges, nothing divides by zero.
    let empty = EventRow {
        frames: 0,
        ..r.clone()
    };
    assert!(handles::fade_in_x(&empty, BOX).is_finite());
    let x = EventRow {
        crossfade: true,
        ..r
    };
    assert_eq!(
        handles::hit(p(20., 12.), &x, BOX),
        Some(RegionHandle::Crossfade)
    );
}

/// Preflight M9: one drag target for both editors.
#[test]
fn a_handle_drags_target_depends_on_its_handle() {
    let r = region(12_000, 24_000, 0.);
    let target = |h, dx, dy, fine| handles::target(&r, h, BOX, dx, dy, fine);
    assert_eq!(
        target(RegionHandle::Gain, 40., -20., false),
        Some(set_gain(4, 5.))
    );
    assert_eq!(
        target(RegionHandle::Gain, 0., -20., true),
        Some(set_gain(4, 1.))
    );
    let fades = |fi, fo| {
        Some(EditCommand::Audio {
            edit: AudioEdit::SetFades {
                event: 4,
                fade_in: fade(fi, FadeShapeRow::Linear),
                fade_out: fade(fo, FadeShapeRow::EqualPower),
            },
        })
    };
    let fade_in = target(RegionHandle::FadeIn, 40., -20., false);
    assert_eq!(
        fade_in,
        handles::fade_command(&r, RegionHandle::FadeIn, 40., BOX)
    );
    assert_eq!(fade_in, fades(36_000, 24_000));
    let fade_out = target(RegionHandle::FadeOut, -20., 7., true);
    assert_eq!(
        fade_out,
        handles::fade_command(&r, RegionHandle::FadeOut, -20., BOX)
    );
    assert_eq!(fade_out, fades(12_000, 36_000));
    assert_eq!(
        target(RegionHandle::Gain, 40., 0., false),
        None,
        "x does not move the gain"
    );
    assert_eq!(
        target(RegionHandle::FadeIn, 0., 30., false),
        None,
        "y does not move a fade"
    );
}

/// `E/RegionDrawing.swift:290-309`.
#[test]
fn the_shape_items_name_each_shape_and_check_the_current_one() {
    let r = region(12_000, 24_000, 0.);
    let list = |r: &EventRow, h| -> Vec<(String, bool)> {
        handles::shape_items(r, h)
            .into_iter()
            .map(|(t, on, _)| (t, on))
            .collect()
    };
    let named = |fade: &str, on: usize| -> Vec<(String, bool)> {
        ["Linear", "Equal Power", "Exponential", "S-Curve"]
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("{fade}: {s}"), i == on))
            .collect()
    };
    assert_eq!(list(&r, RegionHandle::FadeIn), named("Fade In", 0));
    assert_eq!(list(&r, RegionHandle::FadeOut), named("Fade Out", 1));
    let items = handles::shape_items(&r, RegionHandle::FadeIn);
    assert_eq!(items[0].2, None, "already that shape");
    assert_eq!(
        items[3].2,
        handles::shape_command(&r, RegionHandle::FadeIn, FadeShapeRow::SCurve)
    );
    let x = EventRow {
        crossfade: true,
        ..r
    };
    let mut expected = named("Crossfade", 0);
    expected.push(("Remove Crossfade".into(), false));
    assert_eq!(list(&x, RegionHandle::Crossfade), expected);
    assert_eq!(
        handles::shape_items(&x, RegionHandle::Crossfade)[4].2,
        Some(EditCommand::Audio {
            edit: AudioEdit::RemoveCrossfade { event: 4 }
        })
    );
}

// MARK: RegionHandleViewTests, as model tests

/// What a canvas does with a press on a handle: the machine's events
/// become a handle drag (clicks are the canvas's own).
struct Tool {
    machine: ToolMachine<RegionHandleHit>,
    drag: Option<HandleDrag>,
    hit: RegionHandleHit,
}

impl Tool {
    fn on(hit: RegionHandleHit) -> Self {
        Tool {
            machine: ToolMachine::new(),
            drag: None,
            hit,
        }
    }

    fn handle(&mut self, m: &mut DocumentModel, events: Vec<MachineEvent<RegionHandleHit>>) {
        m.handle_drag_events(&mut self.drag, &events, |h| Some(h));
    }

    fn press(&mut self, m: &mut DocumentModel, x: f32, y: f32, k: Modifiers) {
        let e = self.machine.down(self.hit.clone(), p(x, y), 1, k);
        self.handle(m, e);
    }

    fn drag(&mut self, m: &mut DocumentModel, x: f32, y: f32, k: Modifiers) {
        let e = self.machine.drag(p(x, y), k);
        self.handle(m, e);
    }

    fn release(&mut self, m: &mut DocumentModel, x: f32, y: f32, k: Modifiers) {
        let e = self.machine.up(p(x, y), k);
        self.handle(m, e);
    }

    fn escape(&mut self, m: &mut DocumentModel) {
        let e = self.machine.cancel();
        self.handle(m, e);
    }

    fn readout(&self) -> Option<String> {
        self.drag.as_ref().unwrap().readout()
    }
}

/// Region 8 of track 33 as the document holds it, drawn in [`BOX`].
fn hit_of(m: &DocumentModel, handle: RegionHandle) -> RegionHandleHit {
    let row = m.lane_events(LOOP.seq, LOOP.lane)[0].clone();
    assert_eq!(row.id, 8);
    RegionHandleHit {
        lane: LOOP,
        row,
        handle,
        rect: BOX,
    }
}

/// `region_out_fake` with region 8 changed by `change`.
fn with_region(change: impl FnOnce(&mut EventRow)) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(region_out_fake());
    let mut r = EventRow::blank(8, 0, EventKindRow::AudioRegion);
    r.duration = 61_440;
    r.media = Some(5);
    r.frames = 96_000;
    change(&mut r);
    f.set_events(3, 33, vec![r]);
    let m = DocumentModel::new(f.clone()).unwrap();
    f.clear_calls();
    (f, m)
}

/// Region 8 of track 33: press, two moves, release. The fine step is
/// measured from the press, and the release's own modifiers decide the
/// final gain (`E/ArrangementView.swift:431-440`).
#[test]
fn a_gain_drag_is_one_region_gain_step() {
    let f = Arc::new(region_out_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    f.clear_calls();
    let mut t = Tool::on(hit_of(&m, RegionHandle::Gain));
    t.press(&mut m, 80., 11., NONE);
    assert!(t.drag.is_none() && !m.gesture_open(), "a press opens none");
    t.drag(&mut m, 80., -9., NONE);
    assert_eq!(t.readout().as_deref(), Some("+5.0 dB"));
    let d = t.drag.as_ref().unwrap();
    assert_eq!((d.handle(), d.at()), (RegionHandle::Gain, p(80., -9.)));
    t.drag(&mut m, 80., -9., Modifiers::SHIFT);
    assert_eq!(
        t.readout().as_deref(),
        Some("+1.0 dB"),
        "⇧ read while dragging"
    );
    t.release(&mut m, 80., -9., NONE);
    assert!(t.drag.is_none() && !m.gesture_open());
    assert_eq!(edit_calls(&f).first().unwrap(), "begin_edit(Region Gain)");
    assert_eq!(edit_calls(&f).last().unwrap(), "end_edit");
    assert_eq!(
        f.gesture_edits(),
        [set_gain(8, 5.), set_gain(8, 1.), set_gain(8, 5.)]
    );
    assert!(f.edits().is_empty(), "no edit outside the gesture");
}

/// ⇧ pressed only at the release is the release's: the fine gain is kept.
#[test]
fn a_release_reads_its_own_shift_and_point() {
    let (f, mut m) = with_region(|_| {});
    let mut t = Tool::on(hit_of(&m, RegionHandle::Gain));
    t.press(&mut m, 80., 11., NONE);
    t.drag(&mut m, 80., -9., NONE);
    t.release(&mut m, 80., -29., Modifiers::SHIFT);
    assert_eq!(f.gesture_edits().last(), Some(&set_gain(8, 2.)));
    assert_eq!(edit_calls(&f).last().unwrap(), "end_edit");
}

/// `T/RegionHandleViewTests.swift:38-52`; a fade drag has no readout.
#[test]
fn a_fade_drag_is_one_fade_in_step() {
    let (f, mut m) = with_region(|_| {});
    let mut t = Tool::on(hit_of(&m, RegionHandle::FadeIn));
    t.press(&mut m, 1., 12., NONE);
    t.drag(&mut m, 41., 12., NONE);
    assert_eq!(t.readout(), None);
    t.release(&mut m, 41., 12., NONE);
    assert_eq!(
        edit_calls(&f),
        ["begin_edit(Fade In)", "edit_gesture", "end_edit"]
    );
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Audio {
            edit: AudioEdit::SetFades {
                event: 8,
                fade_in: fade(24_000, FadeShapeRow::Linear),
                fade_out: fade(0, FadeShapeRow::Linear),
            }
        })
    );
}

/// `T/RegionHandleViewTests.swift:237-249`: 96 000 frames over 160 points
/// is 600 frames a point; the 12 000-frame crossfade dragged 20 points is
/// 24 000 frames (within the 30 000-frame overlap), 500 ms at 48 kHz.
#[test]
fn a_crossfade_drag_reads_in_ms() {
    let (f, mut m) = with_region(|r| {
        r.fade_in = fade(12_000, FadeShapeRow::Linear);
        r.crossfade = true;
        r.overlap_with = Some(9);
        r.overlap_frames = 30_000;
    });
    let mut t = Tool::on(hit_of(&m, RegionHandle::Crossfade));
    t.press(&mut m, 20., 12., NONE);
    t.drag(&mut m, 30., 12., NONE);
    t.drag(&mut m, 40., 12., NONE);
    assert_eq!(t.readout().as_deref(), Some("500 ms"));
    t.release(&mut m, 40., 12., NONE);
    assert!(t.drag.is_none() && !m.gesture_open());
    assert_eq!(
        edit_calls(&f),
        [
            "begin_edit(Crossfade)",
            "edit_gesture",
            "edit_gesture",
            "end_edit"
        ]
    );
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Audio {
            edit: AudioEdit::Crossfade {
                event: 8,
                length: CrossfadeLengthRow::Frames { frames: 24_000 },
                shape: FadeShapeRow::Linear,
            }
        })
    );
    assert!(f.edits().is_empty(), "no edit outside the gesture");
}

/// Escape and [`DocumentModel::cancel_handle_drag`] abort the drag's own
/// gesture: no end, no undo step.
#[test]
fn a_cancelled_handle_drag_edits_nothing() {
    for escape in [true, false] {
        let (f, mut m) = with_region(|_| {});
        let mut t = Tool::on(hit_of(&m, RegionHandle::Gain));
        t.press(&mut m, 80., 11., NONE);
        t.drag(&mut m, 80., -9., NONE);
        if escape {
            t.escape(&mut m);
        } else {
            assert!(m.cancel_handle_drag(&mut t.drag));
            assert!(!m.cancel_handle_drag(&mut t.drag), "nothing left to drop");
        }
        assert!(t.drag.is_none() && !m.gesture_open());
        t.release(&mut m, 80., -9., NONE);
        assert_eq!(
            edit_calls(&f),
            ["begin_edit(Region Gain)", "edit_gesture", "abort_edit"]
        );
        assert!(f.edits().is_empty());
    }
}

/// Review Focus 1.
#[test]
fn a_handle_drag_ends_only_its_own_gesture() {
    type Act = fn(&mut Tool, &mut DocumentModel);
    let acts: [(&str, Act); 4] = [
        ("move", |t, m| t.drag(m, 80., -29., NONE)),
        ("release", |t, m| t.release(m, 80., -29., NONE)),
        ("escape", |t, m| t.escape(m)),
        ("cancel", |t, m| {
            m.cancel_handle_drag(&mut t.drag);
        }),
    ];
    for (name, act) in acts {
        let (f, mut m) = with_region(|_| {});
        let mut t = Tool::on(hit_of(&m, RegionHandle::Gain));
        t.press(&mut m, 80., 11., NONE);
        t.drag(&mut m, 80., -9., NONE);
        m.cancel_gesture();
        assert!(m.begin_gesture("Other", vec![(3, 33)]));
        let serial = m.gesture_serial();
        let before = edit_calls(&f);
        act(&mut t, &mut m);
        let g = m.gesture().expect(name);
        assert_eq!(g.label, "Other", "{name}");
        assert_eq!(m.gesture_serial(), serial, "{name}");
        assert_eq!(g.applied, None, "{name}");
        assert!(!g.finishing, "{name}");
        assert_eq!(edit_calls(&f), before, "{name} sends nothing");
        assert!(!before.contains(&"end_edit".to_owned()), "{name}");
        // Whatever comes next, the release leaves the drag over.
        t.release(&mut m, 80., -29., NONE);
        assert!(t.drag.is_none(), "{name}");
        assert_eq!(edit_calls(&f), before, "{name}, then the release");
    }
}

/// Another drag open, or the session refusing: no drag begins, and the
/// rest of the press does nothing.
#[test]
fn a_refused_begin_leaves_no_drag() {
    let (f, mut m) = with_region(|_| {});
    assert!(m.begin_gesture("Other", vec![(3, 33)]));
    let mut t = Tool::on(hit_of(&m, RegionHandle::Gain));
    t.press(&mut m, 80., 11., NONE);
    t.drag(&mut m, 80., -9., NONE);
    assert!(t.drag.is_none());
    t.release(&mut m, 80., -9., NONE);
    assert_eq!(m.gesture().unwrap().label, "Other");
    assert_eq!(edit_calls(&f), ["begin_edit(Other)"]);
}

/// A final edit refused by the session: its message is the status and the
/// drag is aborted (`T/RegionHandleViewTests.swift:264-274`).
#[test]
fn a_refused_end_says_why() {
    let (f, mut m) = with_region(|_| {});
    let mut t = Tool::on(hit_of(&m, RegionHandle::Gain));
    t.press(&mut m, 80., 11., NONE);
    t.drag(&mut m, 80., -9., NONE);
    f.set_call_error(
        "edit_gesture",
        Some(VizError::Model {
            message: "the region is locked".into(),
        }),
    );
    t.release(&mut m, 80., -29., NONE);
    assert!(t.drag.is_none() && !m.gesture_open());
    assert_eq!(m.status(), Some("the region is locked"));
    assert_eq!(edit_calls(&f).last().unwrap(), "abort_edit");
}

#[test]
fn an_option_click_resets_the_gain() {
    let (f, mut m) = with_region(|r| r.gain_db = 3.);
    let hit = hit_of(&m, RegionHandle::Gain);
    assert!(!m.reset_gain_click(&hit, NONE), "a plain click selects");
    let corner = hit_of(&m, RegionHandle::FadeIn);
    assert!(!m.reset_gain_click(&corner, Modifiers::OPTION));
    assert!(f.edits().is_empty());
    assert!(m.reset_gain_click(&hit, Modifiers::OPTION));
    assert_eq!(f.edits(), [set_gain(8, 0.)]);
    // Already 0 dB: the click is still that, with nothing to edit.
    let (f, mut m) = with_region(|_| {});
    let hit = hit_of(&m, RegionHandle::Gain);
    assert!(m.reset_gain_click(&hit, Modifiers::OPTION));
    assert!(f.edits().is_empty());
}

/// `T/RegionHandleViewTests.swift:198-208`: ⇧ adds to the selection as it
/// is (its time range too), a plain click replaces it.
#[test]
fn a_handle_click_selects_the_region_alone_or_adds_it() {
    let (_f, mut m) = with_region(|_| {});
    let chords = LaneRef { seq: 3, lane: 31 };
    let range = TickRange { start: 0, end: 960 };
    m.set_selection(SelectionRow {
        time_range: Some(range),
        lanes: vec![chords],
        events: vec![1],
    });
    m.select_region(LOOP, 8, true);
    let both = SelectionRow {
        time_range: Some(range),
        lanes: vec![chords, LOOP],
        events: vec![1, 8],
    };
    assert_eq!(*m.selection(), both);
    m.select_region(LOOP, 8, true);
    assert_eq!(*m.selection(), both, "added once");
    m.select_region(LOOP, 8, false);
    assert_eq!(
        *m.selection(),
        SelectionRow {
            time_range: None,
            lanes: vec![LOOP],
            events: vec![8],
        }
    );
}

// MARK: The fade-shape menu's pick

/// Bumps the snapshot through `idle`, so the lane is read again.
fn next_snapshot_on_idle(f: &FakeSession, m: &mut DocumentModel) {
    let mut s = f.snap();
    s.version += 1;
    for r in &mut s.lane_revs {
        if (r.seq, r.lane) == (3, 33) {
            r.rev = s.version;
        }
    }
    f.set_idle(Some(s));
    m.idle();
}

/// Region 8 with a linear fade in of `length` frames (a crossfade when
/// `crossfade`).
fn faded_row(length: i64, crossfade: bool) -> EventRow {
    let mut r = EventRow::blank(8, 0, EventKindRow::AudioRegion);
    r.duration = 61_440;
    r.media = Some(5);
    r.frames = 96_000;
    r.fade_in = fade(length, FadeShapeRow::Linear);
    r.crossfade = crossfade;
    r
}

/// `region_out_fake` with region 8 carrying a linear fade in of `length`.
fn with_fade(length: i64) -> (Arc<FakeSession>, DocumentModel, LaneRef) {
    let f = Arc::new(region_out_fake());
    f.set_events(3, 33, vec![faded_row(length, false)]);
    let m = DocumentModel::new(f.clone()).unwrap();
    f.clear_calls();
    (f, m, LOOP)
}

/// Review Focus 2: the menu was opened on a 480-frame fade in; it is 960
/// when the shape is picked.
#[test]
fn a_shape_pick_uses_the_row_as_it_is_now() {
    let (f, mut m, lane) = with_fade(480);
    f.set_events(3, 33, vec![faded_row(960, false)]);
    next_snapshot_on_idle(&f, &mut m);
    assert!(m.pick_fade(
        lane,
        8,
        RegionHandle::FadeIn,
        FadePick::Shape(FadeShapeRow::SCurve)
    ));
    let Some(EditCommand::Audio {
        edit: AudioEdit::SetFades { fade_in, .. },
    }) = f.edits().last().cloned()
    else {
        panic!("no SetFades")
    };
    assert_eq!((fade_in.length, fade_in.shape), (960, FadeShapeRow::SCurve));
    let n = f.edits().len();
    f.set_events(3, 33, vec![]);
    next_snapshot_on_idle(&f, &mut m);
    assert!(!m.pick_fade(
        lane,
        8,
        RegionHandle::FadeIn,
        FadePick::Shape(FadeShapeRow::Linear)
    ));
    assert_eq!(f.edits().len(), n, "a region gone: nothing");
}

/// A fade in that became a crossfade (or stopped being one) is not what
/// the menu was opened on: nothing is edited.
#[test]
fn a_pick_on_a_changed_kind_of_fade_in_edits_nothing() {
    let (f, mut m, lane) = with_fade(480);
    let shape = FadePick::Shape(FadeShapeRow::SCurve);
    f.set_events(3, 33, vec![faded_row(480, true)]);
    next_snapshot_on_idle(&f, &mut m);
    assert!(!m.pick_fade(lane, 8, RegionHandle::FadeIn, shape));
    assert!(!m.pick_fade(lane, 8, RegionHandle::FadeIn, FadePick::RemoveCrossfade));
    assert!(f.edits().is_empty(), "became a crossfade: nothing");
    // The crossfade's own menu still works, and keeps its length.
    assert!(m.pick_fade(lane, 8, RegionHandle::Crossfade, shape));
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Audio {
            edit: AudioEdit::Crossfade {
                event: 8,
                length: CrossfadeLengthRow::Frames { frames: 480 },
                shape: FadeShapeRow::SCurve,
            }
        })
    );
    assert!(m.pick_fade(lane, 8, RegionHandle::Crossfade, FadePick::RemoveCrossfade));
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Audio {
            edit: AudioEdit::RemoveCrossfade { event: 8 }
        })
    );
    let n = f.edits().len();
    f.set_events(3, 33, vec![faded_row(480, false)]);
    next_snapshot_on_idle(&f, &mut m);
    assert!(!m.pick_fade(lane, 8, RegionHandle::Crossfade, shape));
    assert!(!m.pick_fade(lane, 8, RegionHandle::Crossfade, FadePick::RemoveCrossfade));
    assert_eq!(f.edits().len(), n, "stopped being one: nothing");
}

/// The same shape, a gain handle and a plain fade's Remove Crossfade
/// change nothing.
#[test]
fn a_pick_that_changes_nothing_is_not_an_edit() {
    let (f, mut m, lane) = with_fade(480);
    let linear = FadePick::Shape(FadeShapeRow::Linear);
    assert!(!m.pick_fade(lane, 8, RegionHandle::FadeIn, linear));
    assert!(!m.pick_fade(lane, 8, RegionHandle::Gain, linear));
    assert!(!m.pick_fade(lane, 9, RegionHandle::FadeIn, linear), "no 9");
    assert!(f.edits().is_empty());
}

/// The menu's items are `shape_items`', each with its pick.
#[test]
fn the_menus_items_are_the_shape_items_with_their_picks() {
    let row = faded_row(480, true);
    let items = region_handles::fade_menu_items(&row, RegionHandle::Crossfade);
    let titles: Vec<_> = handles::shape_items(&row, RegionHandle::Crossfade)
        .into_iter()
        .map(|(t, on, _)| (t, on))
        .collect();
    assert_eq!(
        items
            .iter()
            .map(|(t, on, _)| (t.clone(), *on))
            .collect::<Vec<_>>(),
        titles
    );
    let picks: Vec<_> = items.iter().map(|i| i.2).collect();
    assert_eq!(
        picks,
        [
            FadePick::Shape(FadeShapeRow::Linear),
            FadePick::Shape(FadeShapeRow::EqualPower),
            FadePick::Shape(FadeShapeRow::Exponential),
            FadePick::Shape(FadeShapeRow::SCurve),
            FadePick::RemoveCrossfade,
        ]
    );
}
