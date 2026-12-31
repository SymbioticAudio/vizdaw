//! The arrangement's maths (Swift `TimeAxisTests`, `ScrollingTests`,
//! `GridTests`, `ArrangementLayoutTests`): no GPUI.

mod support;

use std::sync::Arc;

use support::{demo_fake, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{
    AutoScroll, Geometry, GridKind, GridLine, LoopBrace, LoopGrab, MeterBars, PageFollow, Rect,
    RowHeights, RulerSelection, TimeAxis, WheelScroll, a11y_label, a11y_label_in, grid_lines,
    grid_lines_between, label_every, pattern_sketch, sketch,
};
use vizdaw_app::editor::{Division, Snap};
use vizdaw_app::pattern_hits::{Mutes, hit_spans};
use vizdaw_app::testing::beat_row;
use vizdaw_ffi::blocks::{BlockKind, BlockRow, BlockRule};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};
use vizdaw_ffi::selection::TickRange;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;

fn meter(tick: i64, num: u8, den: u8) -> MeterEntryRow {
    MeterEntryRow {
        tick,
        num,
        den,
        sharps: 0,
        minor: false,
    }
}

fn four_four() -> Vec<MeterEntryRow> {
    vec![meter(0, 4, 4)]
}

fn bar_numbers(lines: &[GridLine]) -> Vec<i64> {
    lines
        .iter()
        .filter_map(|l| match l.kind {
            GridKind::Bar(n) => Some(n),
            GridKind::Beat => None,
        })
        .collect()
}

fn block(start: i64, end: i64, ids: &[u64], reference: bool, muted: bool) -> BlockRow {
    BlockRow {
        start,
        end,
        kind: if reference {
            BlockKind::Reference
        } else {
            BlockKind::Events
        },
        events: ids.to_vec(),
        label: reference.then(|| "Groove".to_string()),
        ref_seq: reference.then_some(2),
        muted,
        region: None,
        loops: 1,
        name: None,
        pattern: false,
    }
}

// MARK: TimeAxis

#[test]
fn ticks_and_points_round_trip() {
    let a = TimeAxis::new(100., 1_000);
    assert_eq!(a.x(1_000), 0.);
    assert_eq!(a.x(2_000), 10.);
    assert_eq!(a.tick_at(10.), 2_000);
    assert_eq!(a.width_of_ticks(15_360), 153.6);
    assert_eq!(a.visible_range(100.), 1_000..=11_000);
}

#[test]
fn zoom_keeps_the_tick_under_the_pointer() {
    let a = TimeAxis::new(100., 1_000);
    let z = a.zoom_about(2., 50.);
    assert_eq!(z.ticks_per_point(), 50.);
    assert_eq!(z.tick_at(50.), a.tick_at(50.));
}

#[test]
fn zoom_clamps_to_its_limits() {
    let a = TimeAxis::default();
    assert_eq!(a.ticks_per_point(), 384.);
    assert_eq!(
        a.zoom_about(1e9, 0.).ticks_per_point(),
        TimeAxis::MIN_TICKS_PER_POINT
    );
    assert_eq!(
        a.zoom_about(1e-9, 0.).ticks_per_point(),
        TimeAxis::MAX_TICKS_PER_POINT
    );
    assert_eq!(TimeAxis::MIN_TICKS_PER_POINT, 2.);
    assert_eq!(TimeAxis::MAX_TICKS_PER_POINT, 61_440.);
    // Nonsense factors leave the axis as it is.
    assert_eq!(a.zoom_about(f64::NAN, 0.), a);
    assert_eq!(a.zoom_about(0., 0.), a);
}

#[test]
fn extreme_offsets_clamp_instead_of_trapping() {
    let far = TimeAxis::default().scrolled_by(1e30);
    assert_eq!(far.origin(), TimeAxis::LIMIT);
    assert_eq!(far.tick_at(f32::MAX), TimeAxis::LIMIT);
    let back = TimeAxis::default().scrolled_by(-1e30);
    assert_eq!(back.tick_at(0.), 0, "never left of bar 1");
    assert_eq!(TimeAxis::clamp_tick(f64::NAN), 0);
    assert!(TimeAxis::default().x(i64::MAX).is_finite());
    assert_eq!(
        TimeAxis::default().scrolled_to(f64::INFINITY).origin(),
        TimeAxis::LIMIT
    );
    assert_eq!(TimeAxis::LIMIT, 1 << 50);
    assert_eq!(TimeAxis::new(f64::NAN, 0).ticks_per_point(), 2.);
    assert_eq!(
        TimeAxis::new(f64::INFINITY, i64::MIN).origin(),
        -TimeAxis::LIMIT
    );
    assert_eq!(TimeAxis::default().scrolled_by(f32::NAN).origin(), 0);
    assert_eq!(
        TimeAxis::new(2., TimeAxis::LIMIT).zoom_about(1.5, f32::MAX),
        TimeAxis::new(2., TimeAxis::LIMIT).zoom_about(1.5, f32::MAX),
        "no panic at the far end"
    );
}

/// Owner, 2026-11-05: the user never scrolls or zooms left of bar 1; a
/// count-in's view (left of it) only moves right.
#[test]
fn scroll_and_zoom_stop_at_bar_one() {
    let a = TimeAxis::new(10., 500);
    assert_eq!(a.scrolled_by(-100.).origin(), 0);
    assert_eq!(a.zoom_about(0.01, 400.).origin(), 0);
    let count_in = a.scrolled_to(-3_840.);
    assert_eq!(count_in.origin(), -3_840, "following a count-in");
    assert_eq!(count_in.scrolled_by(-10.).origin(), -3_840);
    assert_eq!(count_in.scrolled_by(10.).origin(), -3_740);
}

#[test]
fn visible_range_with_nan_width_does_not_trap() {
    let r = TimeAxis::default().visible_range(f32::NAN);
    assert_eq!(r.start(), r.end());
}

// MARK: Scrolling

#[test]
fn auto_scroll_starts_near_the_edges() {
    assert_eq!(AutoScroll::speed(100., 400.), 0.);
    assert_eq!(AutoScroll::speed(24., 400.), 0.);
    assert_eq!(AutoScroll::speed(14., 400.), -200.);
    assert_eq!(AutoScroll::speed(390., 400.), 280.);
    assert_eq!(AutoScroll::speed(-500., 400.), -AutoScroll::MAX_SPEED);
    assert_eq!(
        (AutoScroll::EDGE, AutoScroll::RATE, AutoScroll::MAX_SPEED),
        (24., 20., 1_200.)
    );
}

#[test]
fn page_follow_jumps_when_the_playhead_leaves() {
    let a = TimeAxis::new(100., 0);
    assert_eq!(PageFollow::origin(5_000., &a, 400.), None);
    assert_eq!(
        PageFollow::origin(41_000., &a, 400.),
        Some((41_000 - 1_600) as f64)
    );
    assert_eq!(
        PageFollow::origin(-100., &a, 400.),
        Some((-100 - 1_600) as f64)
    );
    assert_eq!(PageFollow::MARGIN, 16.);
}

/// Both ends snap (Swift `RulerSelection.range`); with Snap off the
/// ticks are raw.
#[test]
fn ruler_ranges_ignore_direction_and_snap_both_ends() {
    let a = TimeAxis::new(128., 0);
    let off = Snap {
        enabled: false,
        ..Default::default()
    };
    let r = RulerSelection::range(a.tick_at(250.), 10., &a, &off, &[]);
    assert_eq!(
        r,
        Some(TickRange {
            start: 1_280,
            end: 32_000
        })
    );
    assert_eq!(RulerSelection::range(640, 5., &a, &off, &[]), None, "empty");

    let snap = Snap {
        division: Division::Quarter,
        enabled: true,
        ..Default::default()
    };
    assert_eq!(
        RulerSelection::range(a.tick_at(250.), 10., &a, &snap, &[]),
        Some(TickRange {
            start: 0,
            end: 30_720
        })
    );
    assert_eq!(
        RulerSelection::range(640, 6., &a, &snap, &[]),
        None,
        "both snap to 0"
    );
}

#[test]
fn wheel_lines_scale_to_points_and_trackpad_points_pass_through() {
    assert_eq!(WheelScroll::points(3., -5., true), (3., -5.));
    assert_eq!(WheelScroll::points(1., -2., false), (12., -24.));
}

#[test]
fn one_wheel_notch_zooms_about_ten_percent() {
    assert!((WheelScroll::zoom_factor(1., false) - 1.1).abs() < 1e-9);
    assert!((WheelScroll::zoom_factor(-1., false) - 1. / 1.1).abs() < 1e-9);
    assert!((WheelScroll::zoom_factor(1., true) - 1.01).abs() < 1e-9);
    assert_eq!(WheelScroll::zoom_factor(0., false), 1.);
}

// MARK: Grid

#[test]
fn bars_and_beats_at_normal_zoom() {
    let lines = grid_lines(&TimeAxis::new(128., 0), 960., &four_four());
    assert_eq!(lines.iter().filter(|l| l.kind == GridKind::Beat).count(), 6);
    assert_eq!(bar_numbers(&lines), vec![1, 2, 3]);
    assert_eq!(lines.first().map(|l| l.tick), Some(0));
}

#[test]
fn beats_drop_out_when_they_crowd() {
    let lines = grid_lines_between(&four_four(), 0, 4 * BAR, Q as f64 / 4.);
    assert!(lines.iter().all(|l| l.kind != GridKind::Beat));
    assert_eq!(lines.len(), 5);
}

#[test]
fn bars_thin_out_far_out() {
    // One point per bar: every eighth bar keeps 6 points apart.
    let lines = grid_lines_between(&four_four(), 0, 20 * BAR, BAR as f64);
    assert_eq!(bar_numbers(&lines), vec![1, 9, 17]);
}

#[test]
fn pickup_bars_are_numbered_backwards() {
    let axis = TimeAxis::new(512., 0).scrolled_to((-2 * BAR) as f64);
    let lines = grid_lines(&axis, (2 * BAR / 512) as f32, &four_four());
    let bars: Vec<(i64, i64)> = lines
        .iter()
        .filter_map(|l| match l.kind {
            GridKind::Bar(n) => Some((n, l.tick)),
            GridKind::Beat => None,
        })
        .collect();
    assert_eq!(bars, vec![(-1, -2 * BAR), (0, -BAR), (1, 0)]);
}

#[test]
fn meter_changes_move_the_beats() {
    let m = vec![meter(0, 4, 4), meter(BAR, 3, 4)];
    let lines = grid_lines_between(&m, BAR, BAR + 3 * Q, 128.);
    let ticks: Vec<i64> = lines.iter().map(|l| l.tick).collect();
    assert_eq!(ticks, vec![BAR, BAR + Q, BAR + 2 * Q, BAR + 3 * Q]);
    assert_eq!(lines.last().map(|l| l.kind), Some(GridKind::Bar(3)));
}

#[test]
fn labels_spread_out() {
    assert_eq!(label_every(BAR, 128.), 1);
    assert_eq!(label_every(BAR, BAR as f64 / 10.), 4);
}

#[test]
fn the_grid_is_capped_and_survives_hostile_axes() {
    let lines = grid_lines_between(&four_four(), 0, TimeAxis::LIMIT, 2.);
    assert!(lines.len() <= 4_000);
    let far = TimeAxis::new(61_440., TimeAxis::LIMIT);
    assert!(grid_lines(&far, 10_000., &four_four()).len() <= 4_000);
    assert!(grid_lines(&TimeAxis::default(), f32::NAN, &[]).len() <= 4_000);
}

// MARK: Layout

#[test]
fn blocks_sit_inside_their_rows() {
    let axis = TimeAxis::new(384., 0);
    let g = Geometry::default();
    assert_eq!(g.lane_height, 48.);
    assert_eq!(
        g.block_rect(&block(0, BAR, &[1], false, false), 1, &axis),
        Rect {
            x: 0.,
            y: 50.,
            width: 160.,
            height: 44.
        }
    );
    assert_eq!(
        g.block_rect(&block(BAR, BAR, &[1], false, false), 0, &axis)
            .width,
        4.,
        "zero length stays clickable"
    );
    assert_eq!(g.row_at(47., 2), Some(0));
    assert_eq!(g.row_at(48., 2), Some(1));
    assert_eq!(g.row_at(96., 2), None);
    let scrolled = Geometry {
        vertical_offset: 48.,
        ..g.clone()
    };
    assert_eq!(scrolled.row_at(0., 2), Some(1));
    assert_eq!(scrolled.row_top(1), 0.);
    assert_eq!(g.content_height(2), 144., "one spare row for adding tracks");
}

#[test]
fn the_vertical_offset_stays_inside_the_content() {
    let g = Geometry::default();
    // Two tracks and the add row: 144 high, 100 shown.
    assert_eq!(g.clamp_vertical(-10., 2, 100.), 0.);
    assert_eq!(g.clamp_vertical(30., 2, 100.), 30.);
    assert_eq!(g.clamp_vertical(500., 2, 100.), 44.);
    assert_eq!(g.clamp_vertical(500., 2, 1_000.), 0.);
    assert_eq!(g.clamp_vertical(f32::NAN, 2, 100.), 0.);
}

#[test]
fn accessibility_labels_name_kind_lane_and_bars() {
    assert_eq!(
        a11y_label(
            &block(0, 2 * BAR, &[1, 2], false, false),
            "Chords",
            &four_four()
        ),
        "Block on Chords, bars 1 to 2, 2 events"
    );
    assert_eq!(
        a11y_label(
            &block(BAR, 2 * BAR, &[9], true, true),
            "Groove",
            &four_four()
        ),
        "Reference to Groove on Groove, bar 2, muted"
    );
    assert_eq!(
        a11y_label(&block(0, BAR, &[4], false, false), "Kick", &four_four()),
        "Block on Kick, bar 1, 1 event"
    );
}

#[test]
fn region_blocks_are_named_by_kind_and_name() {
    let region = |kind, name: Option<&str>, muted| BlockRow {
        kind,
        region: Some(7),
        name: name.map(str::to_owned),
        ..block(BAR, 3 * BAR, &[7], false, muted)
    };
    assert_eq!(
        a11y_label(
            &region(BlockKind::MidiRegion, Some("Verse"), false),
            "Chords",
            &four_four()
        ),
        "MIDI region Verse on Chords, bars 2 to 3"
    );
    assert_eq!(
        a11y_label(
            &region(BlockKind::AudioRegion, None, true),
            "Vox",
            &four_four()
        ),
        "Audio region on Vox, bars 2 to 3, muted"
    );
    assert_eq!(
        a11y_label(
            &region(BlockKind::MidiRegion, Some("  "), false),
            "Chords",
            &four_four()
        ),
        "MIDI region on Chords, bars 2 to 3"
    );
}

#[test]
fn blocks_are_split_at_four_beats_of_silence() {
    assert_eq!(
        vizdaw_app::editor::BlockRuleSetting::default().rule(),
        BlockRule::SilenceGap { ticks: 4 * Q }
    );
}

#[test]
fn the_sketch_spans_the_blocks_lowest_to_highest_note() {
    let axis = TimeAxis::new(384., 0);
    let note = |id, tick, pitch| EventRow {
        pitch,
        duration: Q,
        ..EventRow::blank(id, tick, EventKindRow::Note)
    };
    let events = vec![note(1, 0, 60), note(2, Q, 72), note(3, 3 * BAR, 40)];
    let b = block(0, 2 * Q, &[1, 2], false, false);
    let r = Geometry::default().block_rect(&b, 0, &axis);
    let bars = sketch(&b, &r, &events, &axis);
    assert_eq!(bars.len(), 2, "the note after the block is not drawn");
    // The lowest note sits 5 above the bottom, the highest 5 below the top.
    assert_eq!(bars[0].y, r.y + r.height - 5. - 1.);
    assert_eq!(bars[1].y, r.y + 5. - 1.);
    assert_eq!(bars[0].height, 2.);
    assert_eq!(bars[0].width, 40.);
}

// MARK: The model

#[test]
fn the_model_reads_blocks_and_selects_ruler_ranges() {
    let f = Arc::new(demo_fake());
    f.set_blocks(3, 31, vec![block(0, BAR, &[1], false, false)]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert_eq!(m.blocks(31).len(), 1);
    assert!(m.blocks(30).is_empty());
    m.select_range(TickRange { start: 0, end: BAR });
    let s = m.selection();
    assert_eq!(s.time_range, Some(TickRange { start: 0, end: BAR }));
    let lanes: Vec<u64> = s.lanes.iter().map(|l| l.lane).collect();
    assert_eq!(lanes, vec![30, 31], "every track of the shown sequence");
    assert!(s.events.is_empty());
}

#[test]
fn reads_of_one_snapshot_share_their_rows() {
    let f = Arc::new(demo_fake());
    f.set_blocks(3, 31, vec![block(0, BAR, &[1], false, false)]);
    f.set_events(3, 31, vec![EventRow::blank(1, 0, EventKindRow::Note)]);
    let m = DocumentModel::new(f.clone()).unwrap();
    assert!(Arc::ptr_eq(&m.blocks(31), &m.blocks(31)));
    assert!(Arc::ptr_eq(
        &m.shown_lane_events(31),
        &m.shown_lane_events(31)
    ));
    assert_eq!(m.shown_lane_events(31).len(), 1);
}

#[test]
fn one_meter_table_answers_every_bar() {
    let m = vec![meter(0, 4, 4), meter(BAR, 3, 4)];
    let bars = MeterBars::new(&m);
    assert_eq!(bars.bar_at(BAR + 3 * Q).number, 3);
    assert_eq!(bars.bar_at(-1).number, 0);
    let b = block(0, 2 * BAR, &[1, 2], false, false);
    assert_eq!(
        a11y_label_in(&b, "Chords", &bars),
        a11y_label(&b, "Chords", &m)
    );
}

fn tr(start: i64, end: i64) -> TickRange {
    TickRange { start, end }
}

fn bars_snap() -> Snap {
    Snap {
        division: Division::Bar,
        enabled: true,
        ..Default::default()
    }
}

#[test]
fn the_brace_shows_the_set_range_or_the_default_while_looping() {
    let (set, default) = (Some(tr(BAR, 2 * BAR)), Some(tr(0, 4 * BAR)));
    assert_eq!(
        LoopBrace::shown(set, default, false),
        Some((tr(BAR, 2 * BAR), true))
    );
    assert_eq!(
        LoopBrace::shown(set, default, true),
        Some((tr(BAR, 2 * BAR), true))
    );
    assert_eq!(
        LoopBrace::shown(None, default, true),
        Some((tr(0, 4 * BAR), false))
    );
    assert_eq!(LoopBrace::shown(None, default, false), None);
    assert_eq!(LoopBrace::shown(None, None, true), None);
}

#[test]
fn a_press_near_an_end_grabs_it_and_inside_grabs_the_whole() {
    // 1 tick per point is clamped; use 384 per point: a bar is 160 points.
    let a = TimeAxis::default();
    let shown = Some(tr(BAR, 2 * BAR));
    let (x0, x1) = (a.x(BAR), a.x(2 * BAR));
    assert_eq!(LoopBrace::grab(shown, x0 - 4., &a), LoopGrab::Start);
    assert_eq!(LoopBrace::grab(shown, x0 + 4., &a), LoopGrab::Start);
    assert_eq!(LoopBrace::grab(shown, x1 + 4., &a), LoopGrab::End);
    assert_eq!(LoopBrace::grab(shown, x1 - 4., &a), LoopGrab::End);
    assert_eq!(LoopBrace::grab(shown, (x0 + x1) / 2., &a), LoopGrab::Whole);
    assert_eq!(LoopBrace::grab(shown, x0 - 5., &a), LoopGrab::New);
    assert_eq!(LoopBrace::grab(shown, x1 + 5., &a), LoopGrab::New);
    assert_eq!(LoopBrace::grab(None, x0, &a), LoopGrab::New);
    // Narrower than 2 * EDGE: the nearer end wins, End a tie.
    let thin = Some(tr(BAR, BAR + 6 * 384));
    assert_eq!(LoopBrace::grab(thin, a.x(BAR) + 1., &a), LoopGrab::Start);
    assert_eq!(LoopBrace::grab(thin, a.x(BAR) + 5., &a), LoopGrab::End);
    assert_eq!(LoopBrace::grab(thin, a.x(BAR) + 3., &a), LoopGrab::End);
}

#[test]
fn dragging_an_end_snaps_and_never_crosses_the_other() {
    let a = TimeAxis::default();
    let snap = bars_snap();
    let shown = Some(tr(BAR, 2 * BAR));
    let m = four_four();
    // The end, a bar and a bit later, snaps to bar 3.
    let x = a.x(3 * BAR) + 10.;
    assert_eq!(
        LoopBrace::dragged(LoopGrab::End, shown, 2 * BAR, x, &a, &snap, &m),
        Some(tr(BAR, 3 * BAR))
    );
    let x = a.x(BAR / 4);
    assert_eq!(
        LoopBrace::dragged(LoopGrab::Start, shown, BAR, x, &a, &snap, &m),
        Some(tr(0, 2 * BAR))
    );
    // Onto or past the other end: empty.
    assert_eq!(
        LoopBrace::dragged(LoopGrab::Start, shown, BAR, a.x(2 * BAR), &a, &snap, &m),
        None
    );
    assert_eq!(
        LoopBrace::dragged(LoopGrab::End, shown, 2 * BAR, a.x(BAR / 4), &a, &snap, &m),
        None
    );
}

#[test]
fn dragging_the_whole_keeps_its_length_and_stops_at_bar_one() {
    let a = TimeAxis::default();
    let snap = bars_snap();
    let m = four_four();
    let shown = Some(tr(BAR, 3 * BAR));
    let anchor = 2 * BAR;
    let x = a.x(anchor + BAR);
    assert_eq!(
        LoopBrace::dragged(LoopGrab::Whole, shown, anchor, x, &a, &snap, &m),
        Some(tr(2 * BAR, 4 * BAR))
    );
    // Far to the left: stops at 0 with its length.
    assert_eq!(
        LoopBrace::dragged(LoopGrab::Whole, shown, anchor, a.x(0), &a, &snap, &m),
        Some(tr(0, 2 * BAR))
    );
}

#[test]
fn a_new_drag_is_a_ruler_range() {
    let a = TimeAxis::default();
    let snap = bars_snap();
    let m = four_four();
    let anchor = a.tick_at(10.);
    let x = a.x(2 * BAR);
    assert_eq!(
        LoopBrace::dragged(
            LoopGrab::New,
            Some(tr(BAR, 2 * BAR)),
            anchor,
            x,
            &a,
            &snap,
            &m
        ),
        RulerSelection::range(anchor, x, &a, &snap, &m)
    );
    assert_eq!(
        LoopBrace::dragged(LoopGrab::New, None, anchor, 11., &a, &snap, &m),
        None
    );
}

// Slice midi-regions Task 9: region boxes.

fn note(id: u64, tick: i64, region: Option<u64>) -> EventRow {
    EventRow {
        pitch: 60,
        duration: Q,
        region,
        ..EventRow::blank(id, tick, EventKindRow::Note)
    }
}

fn midi_region(id: u64, tick: i64, length: i64) -> EventRow {
    EventRow {
        duration: length,
        ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
    }
}

/// The song with Chords (31) holding region 5 over bar 2, and Groove
/// (30) audio region 8 over bar 1 beside its reference (7).
fn region_song() -> Arc<vizdaw_app::testing::FakeSession> {
    let f = Arc::new(editor_fake());
    f.set_events(
        3,
        31,
        vec![
            midi_region(5, BAR, BAR),
            note(1, BAR, Some(5)),
            note(2, BAR + Q, Some(5)),
        ],
    );
    f.set_events(
        3,
        30,
        vec![EventRow {
            duration: BAR,
            ..EventRow::blank(8, 0, EventKindRow::AudioRegion)
        }],
    );
    f
}

#[test]
fn select_all_selects_every_region() {
    let f = region_song();
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert!(m.arrangement_select_all());
    let mut events = m.selection().events.clone();
    events.sort_unstable();
    assert_eq!(events, [5, 7, 8], "every region and reference, no notes");
    assert_eq!(
        m.selection().time_range,
        Some(TickRange {
            start: 0,
            end: 4 * BAR
        })
    );
    for lane in [30, 31] {
        for b in m.blocks(lane).iter() {
            assert!(m.is_selected(b), "{b:?}");
        }
    }
    // A click on a region box selects the region event only.
    let b = m.blocks(31)[0].clone();
    m.select_block(31, &b, false);
    assert_eq!(m.selection().events, [5]);
}

#[test]
fn block_rule_is_hidden_once_nothing_is_loose() {
    let f = Arc::new(editor_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert!(m.shows_block_rule(), "Chords' note 1 is loose");
    let f2 = region_song();
    let m2 = DocumentModel::new(f2.clone()).unwrap();
    assert!(!m2.shows_block_rule());
    // Read once per snapshot: the next version reads again.
    f.set_events(3, 31, vec![midi_region(5, 0, BAR), note(1, 0, Some(5))]);
    assert!(m.shows_block_rule(), "the same version");
    let mut s = f.snap();
    s.version += 1;
    f.set_idle(Some(s));
    m.idle();
    assert!(!m.shows_block_rule());
    // No sequence shown: nothing to group.
    m.select(None);
    assert!(!m.shows_block_rule());
}

#[test]
fn region_notes_skip_hidden_notes() {
    let f = Arc::new(editor_fake());
    f.set_events(
        3,
        31,
        vec![
            note(1, 0, Some(5)),
            midi_region(5, BAR, BAR),
            note(2, BAR, Some(5)),
            note(3, BAR + Q, None),
            EventRow {
                region: Some(5),
                ..EventRow::blank(4, BAR + Q, EventKindRow::Cc)
            },
            note(10, BAR + 2 * Q, Some(11)),
            note(6, 2 * BAR - 1, Some(5)),
            note(9, 2 * BAR, Some(5)),
        ],
    );
    let m = DocumentModel::new(f.clone()).unwrap();
    let block = m.blocks(31).iter().find(|b| b.region == Some(5)).cloned();
    let block = block.expect("a region block");
    assert_eq!(block.kind, BlockKind::MidiRegion);
    let ids: Vec<u64> = m.region_notes(31, &block).iter().map(|e| e.id).collect();
    assert_eq!(ids, [2, 6], "owned notes in the window only");
    // A block that is no region draws no region notes.
    let loose = block_row_of(0, BAR, &[3]);
    assert!(m.region_notes(31, &loose).is_empty());
}

fn block_row_of(start: i64, end: i64, ids: &[u64]) -> BlockRow {
    block(start, end, ids, false, false)
}

/// MIDI regions Task 18: a song with one MIDI track holding a one-bar
/// region at bar 1 and an empty one at bar 4 and a half, on the real
/// core; (model, lane, first region, second region).
fn looped_song() -> (DocumentModel, u64, u64, u64) {
    use vizdaw_ffi::edit::{EditCommand, RegionEdit};
    let s = vizdaw_ffi::session::Session::new_empty().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    s.new_track(seq, vizdaw_ffi::tracks::TrackKindRow::Midi, None)
        .unwrap();
    let lane = s.lanes(seq).unwrap()[0].id;
    for tick in [0, 3 * BAR + 2 * Q] {
        s.edit(
            EditCommand::Region {
                edit: RegionEdit::Insert {
                    seq,
                    lane,
                    tick,
                    length: BAR,
                    name: None,
                    events: vec![],
                },
            },
            None,
        )
        .unwrap();
    }
    let ids: Vec<u64> = s
        .lane_events(seq, lane)
        .unwrap()
        .events
        .iter()
        .filter(|e| e.kind == EventKindRow::MidiRegion)
        .map(|e| e.id)
        .collect();
    let session: Arc<dyn vizdaw_app::DocSession> = s;
    let mut m = DocumentModel::new(session).unwrap();
    m.select(Some(seq));
    (m, lane, ids[0], ids[1])
}

fn block_of(m: &DocumentModel, lane: u64, region: u64) -> BlockRow {
    m.blocks(lane)
        .iter()
        .find(|b| b.region == Some(region))
        .cloned()
        .expect("the region's box")
}

/// Takes the core's next snapshot, as the idle loop does.
fn catch_up(m: &mut DocumentModel) {
    let s = m.session().snapshot().unwrap();
    m.apply(s);
}

#[test]
fn loop_ghosts_stop_at_the_next_region() {
    let (mut m, lane, first, second) = looped_song();
    let b = block_of(&m, lane, first);
    assert!(m.loop_ghosts(lane, &b).is_empty(), "plays once");
    // Until next region: whole repeats, the last cut at the next region.
    assert!(m.set_region_loop(&b, 0));
    catch_up(&mut m);
    let b = block_of(&m, lane, first);
    assert_eq!(b.loops, 0);
    assert_eq!(
        m.loop_ghosts(lane, &b).to_vec(),
        [
            (BAR, 2 * BAR),
            (2 * BAR, 3 * BAR),
            (3 * BAR, 3 * BAR + 2 * Q)
        ]
    );
    // Four times: three repeats, past the next region.
    assert!(m.set_region_loop(&b, 4));
    catch_up(&mut m);
    let b = block_of(&m, lane, first);
    assert_eq!(
        m.loop_ghosts(lane, &b).to_vec(),
        [(BAR, 2 * BAR), (2 * BAR, 3 * BAR), (3 * BAR, 4 * BAR)]
    );
    // The last region, looped until the next, has no next: the song's
    // end from the other events is bar 4's end, before its first pass
    // ends, so it plays once (ruling R15, fix round 1).
    let last = block_of(&m, lane, second);
    assert!(m.set_region_loop(&last, 0));
    catch_up(&mut m);
    assert!(m.loop_ghosts(lane, &block_of(&m, lane, second)).is_empty());
    // Off: none.
    assert!(m.set_region_loop(&b, 1));
    catch_up(&mut m);
    assert!(m.loop_ghosts(lane, &block_of(&m, lane, first)).is_empty());
    // A block that is no MIDI region has none, and is refused in words.
    let loose = block_row_of(0, BAR, &[first]);
    assert!(m.loop_ghosts(lane, &loose).is_empty());
    assert!(!m.set_region_loop(&loose, 4));
    assert_eq!(m.status(), Some("Loop works on MIDI regions"));
}

#[test]
fn a_taller_row_moves_the_rows_under_it() {
    let g = Geometry {
        tall: RowHeights::new([(1, 100.)]),
        ..Geometry::default()
    };
    assert_eq!(
        [g.row_height(0), g.row_height(1), g.row_height(2)],
        [48., 100., 48.]
    );
    assert_eq!([g.row_top(0), g.row_top(1), g.row_top(2)], [0., 48., 148.]);
    assert_eq!(g.row_at(47., 3), Some(0));
    assert_eq!(g.row_at(48., 3), Some(1));
    assert_eq!(g.row_at(147., 3), Some(1));
    assert_eq!(g.row_at(148., 3), Some(2));
    assert_eq!(g.row_at(195., 3), Some(2));
    assert_eq!(g.row_at(196., 3), None);
    assert_eq!(g.content_height(3), 4. * 48. + 52.);
    // Under a scroll and a top band.
    let g = Geometry {
        vertical_offset: 60.,
        top_band: 64.,
        ..g
    };
    assert_eq!(g.row_top(2), 64. + 148. - 60.);
    assert_eq!(g.row_at(64., 3), Some(1));
    assert_eq!(g.row_at(63., 3), None);
    assert_eq!(g.row_at(f32::NAN, 3), None);
}

// MARK: Patterns

/// Region 5 of `editor_fake`'s Groove (30) as a pattern, "Beat".
fn beat_model(bars: i64) -> (Arc<support::FakeSession>, DocumentModel) {
    let f = Arc::new(editor_fake());
    f.set_events(3, 30, vec![beat_row(5, BAR, bars)]);
    f.set_blocks(3, 30, vec![]);
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

#[test]
fn a_patterns_box_draws_its_hits() {
    let (_, m) = beat_model(1);
    let b = m.blocks(30)[0].clone();
    assert!(b.pattern);
    let axis = TimeAxis::new(384., 0);
    let r = Geometry::default().block_rect(&b, 0, &axis);
    assert_eq!(r.x, 160.);
    let patterns = m.shown_lane_patterns(30);
    let notes = pattern_sketch(&b, &r, &patterns, &axis, (b.start, b.end));
    let xs: Vec<f32> = notes.iter().map(|n| n.x).collect();
    assert_eq!(xs, [160., 200., 240., 280.], "kick and snare in turn");
    assert!(notes[0].y > notes[1].y, "the snare is higher");
    assert_eq!(notes[0].y, notes[2].y);
    // Only what is asked for, at the same heights.
    let half = pattern_sketch(&b, &r, &patterns, &axis, (b.start, b.start + Q));
    assert_eq!(half, notes[..1]);
    // An ordinary region's own notes are none of its.
    assert!(sketch(&b, &r, &m.shown_lane_events(30), &axis).is_empty());
}

#[test]
fn a_patterns_label_says_pattern() {
    let (_, m) = beat_model(2);
    let b = m.blocks(30)[0].clone();
    assert_eq!(
        a11y_label(&b, "Groove", &four_four()),
        "Pattern Beat on Groove, bars 2 to 3"
    );
}

/// Far out, the hits of one pitch that would touch are one shape: what is
/// drawn depends on the width, not on the pattern.
#[test]
fn a_dense_pattern_far_out_draws_few_shapes() {
    let (_, m) = beat_model(1_000);
    let b = m.blocks(30)[0].clone();
    let patterns = m.shown_lane_patterns(30);
    assert_eq!(patterns.all_hits().len(), 4_000);
    // 4 000 bars across 1 000 points: a hit every 1/16 point.
    let axis = TimeAxis::new(61_440., 0);
    let near = hit_spans(patterns.all_hits(), &TimeAxis::new(384., 0));
    assert_eq!(near.len(), 4_000, "apart when they show apart");
    let far = hit_spans(patterns.all_hits(), &axis);
    assert_eq!(far.len(), 2, "one run a pitch: {far:?}");
    assert_eq!(far[0].start, b.start);
}

/// Many rows of rolls: the box draws two shapes a point at most, and the
/// hits that would hide each other once.
#[test]
fn a_crowded_box_draws_two_shapes_a_point_at_most() {
    let f = Arc::new(editor_fake());
    let mut beat = beat_row(5, 0, 8);
    let p = beat.pattern.as_mut().unwrap();
    let kick = p.rows[0].clone();
    p.rows = (0..32)
        .map(|i| {
            let mut row = kick.clone();
            (row.id, row.note) = (u64::from(i) + 1, 36 + i);
            for step in &mut row.steps {
                (step.velocity, step.repeats) = (100 << 9, 2);
            }
            row
        })
        .collect();
    f.set_events(3, 30, vec![beat]);
    f.set_blocks(3, 30, vec![]);
    let m = DocumentModel::new(f.clone()).unwrap();
    let b = m.blocks(30)[0].clone();
    let patterns = m.shown_lane_patterns(30);
    assert_eq!(patterns.all_hits().len(), 32 * 32 * 8);
    for ticks_per_point in [96., 384., 1_000., 4_000., 20_000.] {
        let axis = TimeAxis::new(ticks_per_point, 0);
        let r = Geometry::default().block_rect(&b, 0, &axis);
        let shapes = pattern_sketch(&b, &r, &patterns, &axis, (b.start, b.end));
        assert!(!shapes.is_empty());
        assert!(
            shapes.len() as f32 <= 2. * r.width + 40.,
            "{} shapes in {} points",
            shapes.len(),
            r.width
        );
    }
}

/// The box and its shapes for a pattern on Groove, the whole of it seen.
fn drawn_in_box(beat: EventRow, axis: &TimeAxis) -> Vec<Rect> {
    let f = Arc::new(editor_fake());
    f.set_events(3, 30, vec![beat]);
    f.set_blocks(3, 30, vec![]);
    let m = DocumentModel::new(f.clone()).unwrap();
    let b = m.blocks(30)[0].clone();
    let r = Geometry::default().block_rect(&b, 0, axis);
    let patterns = m.shown_lane_patterns(30);
    pattern_sketch(&b, &r, &patterns, axis, (b.start, b.end))
}

/// What is drawn is what plays: a muted row goes, and the others stay at
/// their heights.
#[test]
fn a_muted_row_is_left_out_of_the_box() {
    let axis = TimeAxis::new(384., 0);
    let full = drawn_in_box(beat_row(5, BAR, 1), &axis);
    assert_eq!(full.len(), 4);
    let mut beat = beat_row(5, BAR, 1);
    beat.pattern.as_mut().unwrap().rows[1].mute = true;
    let kicks = drawn_in_box(beat.clone(), &axis);
    assert_eq!(kicks, [full[0], full[2]]);
    // The whole region muted: its box says so, and shows what it holds.
    beat.mute = true;
    assert_eq!(drawn_in_box(beat, &axis), full);
}

/// Crowded as it is, a box draws the same shapes wherever the view is.
#[test]
fn scrolling_a_crowded_box_changes_no_shape() {
    let f = Arc::new(editor_fake());
    let mut beat = beat_row(5, 0, 40);
    let p = beat.pattern.as_mut().unwrap();
    let kick = p.rows[0].clone();
    p.rows = (0..32u8)
        .map(|i| {
            let mut row = kick.clone();
            (row.id, row.note) = (u64::from(i) + 1, 36 + i);
            // Lines with gaps of many lengths, two pitches on some.
            row.steps.truncate(usize::from(5 + i % 11));
            for (n, step) in row.steps.iter_mut().enumerate() {
                step.velocity = if n < 2 { 100 << 9 } else { 0 };
            }
            row
        })
        .collect();
    f.set_events(3, 30, vec![beat]);
    f.set_blocks(3, 30, vec![]);
    let m = DocumentModel::new(f.clone()).unwrap();
    let b = m.blocks(30)[0].clone();
    let patterns = m.shown_lane_patterns(30);
    let axis = TimeAxis::new(2_000., 0);
    let r = Geometry::default().block_rect(&b, 0, &axis);
    // The parts of the shapes between two ticks, by line and place.
    let seen = |shapes: Vec<Rect>, from: i64, to: i64| {
        let view = Rect {
            x: axis.x(from),
            width: axis.width_of_ticks(to - from),
            ..r
        };
        let mut parts: Vec<_> = shapes
            .iter()
            .filter_map(|s| s.intersection(&view))
            .filter(|s| s.width > 0.01)
            .map(|s| [s.y, s.x, s.width].map(|v| (v * 100.).round() as i64))
            .collect();
        parts.sort_unstable();
        parts
    };
    let whole = pattern_sketch(&b, &r, &patterns, &axis, (b.start, b.end));
    assert!(whole.len() < patterns.all_hits().len() / 2, "it is joined");
    for i in 0..300 {
        let from = i * 7_001;
        let to = from + 200_000;
        let part = pattern_sketch(&b, &r, &patterns, &axis, (from, to));
        let (part, whole) = (seen(part, from, to), seen(whole.clone(), from, to));
        // To a fiftieth of a point: the parts are cut in two ways.
        let near = |a: &[i64; 3], b: &[i64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 2);
        let same = part.len() == whole.len() && part.iter().zip(&whole).all(|(a, b)| near(a, b));
        assert!(same, "scrolled to {from}: {part:?}, not {whole:?}");
    }
}

#[test]
fn muted_and_sounding_hits_are_never_one_shape() {
    let f = Arc::new(editor_fake());
    let mut beat = beat_row(5, 0, 100);
    // Two rows on one note, the second muted.
    let row = &mut beat.pattern.as_mut().unwrap().rows[1];
    (row.note, row.mute) = (36, true);
    f.set_events(3, 30, vec![beat]);
    let m = DocumentModel::new(f.clone()).unwrap();
    let patterns = m.shown_lane_patterns(30);
    let p = &patterns.regions()[0];
    let axis = TimeAxis::new(61_440., 0);
    let far = patterns.spans_in(p, (0, p.end), &axis, |_| true);
    let muted: Vec<bool> = far.iter().map(|s| s.muted).collect();
    assert_eq!(muted, [false, true], "{far:?}");
    assert_eq!(p.mutes, Mutes::Some);
}

/// A hit the region's end cuts is as long as it sounds.
#[test]
fn a_hit_stops_at_the_regions_end() {
    let f = Arc::new(editor_fake());
    let mut beat = beat_row(5, BAR, 1);
    beat.duration = 2 * Q + 500;
    f.set_events(3, 30, vec![beat]);
    let m = DocumentModel::new(f.clone()).unwrap();
    let hits = m.shown_lane_patterns(30);
    let lengths: Vec<i64> = hits.all_hits().iter().map(|h| h.length).collect();
    assert_eq!(lengths, [Q / 8, Q / 8, 500]);
}
