//! The shared segment editor: points, the drawn path, hit testing, edits
//! and the shape menu.

use vizdaw_app::arrangement::TimeAxis;
use vizdaw_app::automation_lane::{
    LaneHit, LanePoint, LaneView, add_point, automation_points, bend_from_drag, can_curve,
    curve_path, hit, shape_menu, shift_segment, tempo_map_of, tempo_points,
};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow as T, EventKindRow, EventRow, SegmentShapeRow as S,
    TempoPointRow,
};

const PPQ: i64 = 15_360;
const BAR: i64 = 4 * PPQ;

fn p(tick: i64, value: f64, shape: S) -> LanePoint {
    LanePoint {
        id: Some(1),
        tick,
        value,
        shape,
    }
}

fn view(tpp: f64) -> LaneView {
    LaneView {
        axis: TimeAxis::new(tpp, 0),
        top: 10.0,
        height: 100.0,
        min: 0.0,
        max: 1.0,
    }
}

fn flat_tempo() -> core_model::tempo::TempoMap {
    tempo_map_of(&[TempoPointRow {
        tick: 0,
        bpm: 120.0,
        shape: S::Hold,
    }])
}

fn fader() -> T {
    T::StripFader { strip: 1 }
}

#[test]
fn points_are_sorted_and_filtered_by_target() {
    let mk = |id, tick, target, v| EventRow {
        automation: Some(AutomationRow {
            target,
            value: v,
            shape: S::Hold,
        }),
        ..EventRow::blank(id, tick, EventKindRow::Automation)
    };
    let events = vec![
        mk(1, 200, fader(), 0.2),
        mk(2, 100, T::StripPan { strip: 1 }, 0.5),
        mk(3, 100, fader(), 0.1),
        EventRow::blank(4, 0, EventKindRow::Cc),
    ];
    let pts = automation_points(&events, fader());
    assert_eq!(
        pts.iter().map(|q| q.id).collect::<Vec<_>>(),
        [Some(3), Some(1)]
    );
    assert_eq!(pts[0].shape, S::Hold);
    let tp = tempo_points(&[TempoPointRow {
        tick: 0,
        bpm: 100.0,
        shape: S::Straight,
    }]);
    assert_eq!(tp[0].id, None);
    assert_eq!(tp[0].value, 100.0);
}

#[test]
fn add_point_inside_curve_copies_shape() {
    let pts = [p(0, 0.0, S::EaseIn { bend: 500 }), p(960, 1.0, S::Straight)];
    assert_eq!(add_point(&pts, 480, 0.3).shape, S::EaseIn { bend: 500 });
}

#[test]
fn add_point_after_last_is_straight() {
    let pts = [p(0, 0.0, S::Hold), p(960, 1.0, S::Hold)];
    assert_eq!(add_point(&pts, 2000, 0.3).shape, S::Straight);
    assert_eq!(add_point(&pts, -5, 0.3).shape, S::Straight);
    assert_eq!(add_point(&[], 5, 0.3).shape, S::Straight);
}

#[test]
fn bend_drag_directions() {
    assert_eq!(
        bend_from_drag(S::Straight, -24.0, 48.0),
        S::EaseOut { bend: 1000 }
    );
    assert_eq!(
        bend_from_drag(S::Straight, 12.0, 48.0),
        S::EaseIn { bend: 500 }
    );
    assert_eq!(
        bend_from_drag(S::EaseIn { bend: 9 }, 1.0, 48.0),
        S::Straight
    );
    assert_eq!(
        bend_from_drag(S::SCurve { bend: 500 }, -6.0, 48.0),
        S::SCurve { bend: 250 }
    );
    assert_eq!(
        bend_from_drag(S::Hold, 200.0, 48.0),
        S::EaseIn { bend: 1000 }
    );
    assert_eq!(bend_from_drag(S::Straight, f32::NAN, 48.0), S::Straight);
}

#[test]
fn bend_refused_on_mute_and_velocity_scale() {
    assert!(!can_curve(Some(T::StripMute { strip: 1 }), false));
    assert!(!can_curve(Some(T::StripSolo { strip: 1 }), false));
    assert!(!can_curve(Some(T::VelocityScale { dest: 1 }), false));
    assert!(!can_curve(Some(T::PluginParam { slot: 1, param: 1 }), true));
    assert!(can_curve(Some(T::PluginParam { slot: 1, param: 1 }), false));
    assert!(can_curve(Some(fader()), false));
    assert!(can_curve(None, false));
}

#[test]
fn curve_path_hits_both_ends() {
    let v = view(BAR as f64 / 100.0);
    let pts = [p(0, 0.2, S::EaseIn { bend: 700 }), p(BAR, 0.9, S::Straight)];
    let path = curve_path(&pts, &v, &flat_tempo(), 200.0, false);
    let y_at = |x: f32| path.iter().find(|q| (q.0 - x).abs() < 1e-3).unwrap().1;
    assert!((y_at(0.0) - v.y(0.2)).abs() < 0.5);
    assert!((y_at(100.0) - v.y(0.9)).abs() < 0.5);
    assert!((y_at(200.0) - v.y(0.9)).abs() < 0.5, "flat after the last");
}

#[test]
fn curve_path_all_points_left_of_the_view_is_a_flat_line() {
    // The view starts at tick 4 bars; the points are before it.
    let v = LaneView {
        axis: TimeAxis::new(BAR as f64 / 100.0, 4 * BAR),
        ..view(1.0)
    };
    let pts = [p(0, 0.2, S::EaseIn { bend: 500 }), p(BAR, 0.9, S::Straight)];
    let path = curve_path(&pts, &v, &flat_tempo(), 200.0, false);
    assert_eq!(path, vec![(0.0, v.y(0.9)), (200.0, v.y(0.9))]);
}

#[test]
fn curve_path_all_points_right_of_the_view_is_a_flat_line() {
    let v = LaneView {
        axis: TimeAxis::new(BAR as f64 / 100.0, 0),
        ..view(1.0)
    };
    let pts = [
        p(4 * BAR, 0.2, S::EaseIn { bend: 500 }),
        p(5 * BAR, 0.9, S::Straight),
    ];
    let path = curve_path(&pts, &v, &flat_tempo(), 200.0, false);
    assert_eq!(path, vec![(0.0, v.y(0.2)), (200.0, v.y(0.2))]);
}

#[test]
fn curve_path_zero_length_segment_has_no_nan() {
    let v = view(10.0);
    let pts = [p(100, 0.2, S::Straight), p(100, 0.8, S::Straight)];
    for tempo_lane in [false, true] {
        let path = curve_path(&pts, &v, &flat_tempo(), 100.0, tempo_lane);
        assert!(!path.is_empty());
        assert!(path.iter().all(|q| q.0.is_finite() && q.1.is_finite()));
    }
    assert!(curve_path(&[], &v, &flat_tempo(), 100.0, false).is_empty());
}

#[test]
fn hold_draws_a_step() {
    let v = view(BAR as f64 / 100.0);
    let pts = [p(0, 0.2, S::Hold), p(BAR, 0.9, S::Straight)];
    let path = curve_path(&pts, &v, &flat_tempo(), 200.0, false);
    let at100: Vec<f32> = path.iter().filter(|q| q.0 == 100.0).map(|q| q.1).collect();
    assert_eq!(at100, [v.y(0.2), v.y(0.9)]);
}

#[test]
fn curve_path_follows_seconds_not_ticks() {
    // 60 BPM for bar 1 (4 s), 120 BPM for bar 2 (2 s).
    let tempo = tempo_map_of(&[
        TempoPointRow {
            tick: 0,
            bpm: 60.0,
            shape: S::Hold,
        },
        TempoPointRow {
            tick: BAR,
            bpm: 120.0,
            shape: S::Hold,
        },
    ]);
    let v = view(2.0 * BAR as f64 / 200.0);
    let pts = [p(0, 0.0, S::Straight), p(2 * BAR, 1.0, S::Straight)];
    let path = curve_path(&pts, &v, &tempo, 200.0, false);
    let y = path.iter().find(|q| (q.0 - 100.0).abs() < 1e-3).unwrap().1;
    let rise = (v.y(0.0) - y) / (v.y(0.0) - v.y(1.0));
    assert!((rise - 2.0 / 3.0).abs() < 0.01, "rise {rise}");
    // The tempo lane itself goes by ticks.
    let path = curve_path(&pts, &v, &tempo, 200.0, true);
    let y = path.iter().find(|q| (q.0 - 100.0).abs() < 1e-3).unwrap().1;
    let rise = (v.y(0.0) - y) / (v.y(0.0) - v.y(1.0));
    assert!((rise - 0.5).abs() < 0.01, "rise {rise}");
}

#[test]
fn hit_prefers_points_then_segments() {
    let v = view(BAR as f64 / 100.0);
    let pts = [p(0, 0.0, S::Straight), p(BAR, 1.0, S::Straight)];
    let t = flat_tempo();
    // Near the first point: the point wins over the segment through it.
    assert_eq!(hit(&pts, &v, &t, (2.0, v.y(0.0) - 1.0)), LaneHit::Point(0));
    assert_eq!(hit(&pts, &v, &t, (99.0, v.y(1.0))), LaneHit::Point(1));
    // On the line halfway.
    assert_eq!(
        hit(&pts, &v, &t, (50.0, v.y(0.5) + 3.0)),
        LaneHit::Segment(0)
    );
    // Away from the line.
    match hit(&pts, &v, &t, (50.0, v.y(0.5) + 30.0)) {
        LaneHit::Empty { tick, value } => {
            assert_eq!(tick, BAR / 2);
            assert!((value - 0.2).abs() < 1e-6, "{value}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn shape_menu_copy_and_order() {
    let m = shape_menu(S::Hold, true);
    let labels: Vec<_> = m.items.iter().map(|i| i.label).collect();
    assert_eq!(
        labels,
        ["Straight", "Ease In", "Ease Out", "S-Curve", "Hold"]
    );
    assert_eq!(m.items[1].shape, S::EaseIn { bend: 500 });
    assert_eq!(m.items[2].shape, S::EaseOut { bend: 500 });
    assert_eq!(m.items[3].shape, S::SCurve { bend: 500 });
    assert_eq!(m.current, S::Hold);
    assert!(m.enabled);
    assert!(!shape_menu(S::Straight, false).enabled);
}

#[test]
fn shift_segment_clamps() {
    let pts = [
        p(0, 0.9, S::Straight),
        p(10, 0.5, S::Straight),
        p(20, 0.1, S::Straight),
    ];
    assert_eq!(shift_segment(&pts, 0, 0.3, 0.0, 1.0), [(0, 1.0), (1, 0.8)]);
    assert_eq!(shift_segment(&pts, 1, -0.3, 0.0, 1.0), [(1, 0.2), (2, 0.0)]);
}
