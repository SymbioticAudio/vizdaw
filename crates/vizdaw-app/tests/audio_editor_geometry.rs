//! The Audio Editor's time axis, region handles and geometry: Swift
//! `AudioEditorGeometryTests` (`app/Tests/VizDAWEditorsTests/
//! AudioEditorGeometryTests.swift`) and `FrameAxisTests`
//! (`app/Tests/VizDAWAppModelTests/FrameAxisTests.swift`), plus the edges.
//!
//! Swift's `CGFloat` is `f64`; the geometry here is `f32` points. Where a
//! Swift assertion held within `1e-9` or `1e-6`, these hold within `TOL`
//! (1e-3 points). Swift's `dx: 1e300` is `f32::MAX` here, the largest
//! finite `f32`.

use vizdaw_app::arrangement::{Point, Rect};
use vizdaw_app::audio_editor::geometry::{self as g, AudioHandle, FrameSpan};
use vizdaw_app::audio_editor::handles::{self as rh, RegionHandle};
use vizdaw_app::audio_editor::{AudioEditorEntry, FrameAxis};
use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeRow, FadeShapeRow};
use vizdaw_ffi::overviews::{OverviewRows, OverviewStateRow};

/// The tolerance in points for Swift's `CGFloat` comparisons.
const TOL: f32 = 1e-3;
const MINUS: &str = "\u{2212}";
const MEDIA: u64 = 96_000;

fn p(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn ax(fpp: f64, origin: f64) -> FrameAxis {
    FrameAxis {
        frames_per_point: fpp,
        origin_frame: origin,
    }
}

/// A region at media offset 24 000, 48 000 frames long, in a 96 000-frame
/// file (Swift's `region()`, `:11-24`).
fn region_with(fade_in: i64, fade_out: i64, gain: f32, offset: u64, frames: u64) -> EventRow {
    EventRow {
        duration: 61_440,
        media: Some(7),
        source_offset: offset,
        frames,
        gain_db: gain,
        fade_in: FadeRow {
            length: fade_in,
            shape: FadeShapeRow::Linear,
        },
        fade_out: FadeRow {
            length: fade_out,
            shape: FadeShapeRow::EqualPower,
        },
        ..EventRow::blank(4, 0, EventKindRow::AudioRegion)
    }
}

fn region() -> EventRow {
    region_with(0, 0, 0., 24_000, 48_000)
}

fn at(offset: u64, frames: u64) -> EventRow {
    region_with(0, 0, 0., offset, frames)
}

/// 480 points wide at 100 frames per point (`:84-85`).
fn wave() -> Rect {
    rect(44., 18., 600., 100.)
}

fn axis() -> FrameAxis {
    ax(100., 0.)
}

fn identity(f: u64) -> u64 {
    f
}

fn trim_cmd(front: i64, back: i64) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::Trim {
            event: 4,
            front_frames: front,
            back_frames: back,
        },
    }
}

fn fades_cmd(i: i64, o: i64) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::SetFades {
            event: 4,
            fade_in: FadeRow {
                length: i,
                shape: FadeShapeRow::Linear,
            },
            fade_out: FadeRow {
                length: o,
                shape: FadeShapeRow::EqualPower,
            },
        },
    }
}

fn gain_cmd(db: f32) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::SetGain {
            event: 4,
            gain_db: db,
        },
    }
}

fn target(r: &EventRow, h: AudioHandle, dx: f32, dy: f32, fine: bool) -> Option<EditCommand> {
    g::target(
        r,
        h,
        dx,
        dy,
        fine,
        &axis(),
        MEDIA,
        100_000,
        wave(),
        &identity,
    )
}

fn hit_in(r: &EventRow, x: f32, y: f32, w: Rect) -> Option<AudioHandle> {
    g::hit(p(x, y), r, &ax(100., 0.), w)
}

fn w800() -> Rect {
    rect(0., 0., 800., 100.)
}

// MARK: AudioEditorGeometryTests

#[test]
fn trim_drags_clamp_to_the_file_and_the_region() {
    let r = region();
    let trim = |h: AudioHandle, dx: f32, m: u64, room: u64| {
        g::trim_command(&r, h, dx, 100., m, room, &identity)
    };
    let t = |h, dx| trim(h, dx, MEDIA, 100_000);
    assert_eq!(t(AudioHandle::Start, -1000.), Some(trim_cmd(-24_000, 0)));
    assert_eq!(t(AudioHandle::Start, 1000.), Some(trim_cmd(47_999, 0)));
    assert_eq!(
        trim(AudioHandle::Start, -1000., MEDIA, 10_000),
        Some(trim_cmd(-10_000, 0))
    );
    assert_eq!(trim(AudioHandle::Start, -1000., MEDIA, 0), None);
    assert_eq!(
        trim(AudioHandle::Start, 10., MEDIA, 0),
        Some(trim_cmd(1000, 0))
    );
    assert_eq!(t(AudioHandle::End, 1000.), Some(trim_cmd(0, -24_000)));
    assert_eq!(t(AudioHandle::End, -1000.), Some(trim_cmd(0, 47_999)));
    assert_eq!(t(AudioHandle::Start, 0.004), None);
    assert_eq!(t(AudioHandle::Start, f32::NAN), None);
    assert_eq!(t(AudioHandle::Start, f32::INFINITY), None);
    assert_eq!(trim(AudioHandle::End, 10., 50_000, 100_000), None);
    assert_eq!(
        trim(AudioHandle::End, -10., 50_000, 100_000),
        Some(trim_cmd(0, 1000))
    );
    assert_eq!(t(AudioHandle::Gain, 10.), None);
    assert_eq!(AudioHandle::Start.label(), "Trim Start");
    assert_eq!(AudioHandle::End.label(), "Trim End");
}

/// Zero-crossing snapping (plan release-fixes Task 7): the new start and
/// end, in media frames, snap before front and back are worked out.
#[test]
fn trim_snaps_both_edges() {
    let r = region();
    let snap = |f: u64| f / 100 * 100;
    let trim =
        |h: AudioHandle, dx: f32, room: u64| g::trim_command(&r, h, dx, 100., MEDIA, room, &snap);
    // The start moves to 25 023, snapped to 25 000: front 1 000.
    assert_eq!(
        trim(AudioHandle::Start, 10.23, 100_000),
        Some(trim_cmd(1000, 0))
    );
    // The end moves to 70 963, snapped to 70 900: back 1 100.
    assert_eq!(
        trim(AudioHandle::End, -10.37, 100_000),
        Some(trim_cmd(0, 1100))
    );
    assert_eq!(
        trim(AudioHandle::Start, -10.23, 100_000),
        Some(trim_cmd(-1100, 0))
    );
    // A snap back onto the edge is no change.
    assert_eq!(trim(AudioHandle::Start, 0.5, 100_000), None);
    // A snap is still held to the room before the region.
    assert_eq!(trim(AudioHandle::Start, -1.5, 120), Some(trim_cmd(-120, 0)));
    // Through the drag's target too.
    assert_eq!(
        g::target(
            &r,
            AudioHandle::Start,
            10.23,
            0.,
            false,
            &axis(),
            MEDIA,
            100_000,
            wave(),
            &snap
        ),
        Some(trim_cmd(1000, 0))
    );
    // Without a snapper: as before.
    assert_eq!(
        g::trim_command(
            &r,
            AudioHandle::Start,
            10.23,
            100.,
            MEDIA,
            100_000,
            &identity
        ),
        Some(trim_cmd(1023, 0))
    );
}

#[test]
fn fade_drags_stop_at_the_other_fade() {
    let r = region_with(12_000, 12_000, 0., 24_000, 48_000);
    assert_eq!(
        target(&r, AudioHandle::FadeIn, 500., 0., false),
        Some(fades_cmd(36_000, 12_000))
    );
    assert_eq!(
        target(&r, AudioHandle::FadeOut, -500., 0., false),
        Some(fades_cmd(12_000, 36_000))
    );
    assert_eq!(
        target(&r, AudioHandle::FadeIn, -1000., 0., false),
        Some(fades_cmd(0, 12_000))
    );
    assert_eq!(target(&r, AudioHandle::FadeIn, f32::NAN, 0., false), None);
    assert_eq!(
        target(&r, AudioHandle::FadeIn, f32::MAX, 0., false),
        Some(fades_cmd(36_000, 12_000))
    );
    // M4: the arrangement's own helper no longer traps either.
    let bx = rect(0., 0., 480., 40.);
    assert_eq!(rh::fades(&r, RegionHandle::FadeIn, f32::MAX, bx).0, 36_000);
    assert_eq!(
        rh::fades(&r, RegionHandle::FadeIn, f32::INFINITY, bx).0,
        36_000
    );
    assert_eq!(
        rh::fades(&r, RegionHandle::FadeOut, f32::NEG_INFINITY, bx).1,
        36_000
    );
    assert_eq!(rh::fades(&r, RegionHandle::FadeIn, f32::NAN, bx).0, 12_000);
}

#[test]
fn gain_drag_follows_the_arrangements_rate() {
    let r = region();
    assert_eq!(
        target(&r, AudioHandle::Gain, 0., -20., false),
        Some(gain_cmd(5.0))
    );
    assert_eq!(
        target(&r, AudioHandle::Gain, 0., -20., true),
        Some(gain_cmd(1.0))
    );
    assert_eq!(
        target(&r, AudioHandle::Gain, 0., 10_000., false),
        Some(gain_cmd(-144.))
    );
    assert_eq!(target(&r, AudioHandle::Gain, 50., 0., false), None);
    assert_eq!(target(&r, AudioHandle::Gain, 0., f32::NAN, false), None);
}

#[test]
fn at_sixteen_points_the_gain_band_is_reachable() {
    let w = w800();
    let a = ax(100., 0.);
    let left = a.x(24_000.);
    let hit = |frames: u64, dx: f32, y: f32| g::hit(p(left + dx, y), &at(24_000, frames), &a, w);
    assert_eq!(
        hit(1600, 8., 3.),
        Some(AudioHandle::Gain),
        "16.0 points wide: the top 6 points"
    );
    assert_eq!(hit(1600, 2., 50.), Some(AudioHandle::Start));
    assert_eq!(hit(1600, 14., 50.), Some(AudioHandle::End));
    assert_eq!(
        hit(1590, 8., 3.),
        Some(AudioHandle::Gain),
        "15.9 points: unchanged"
    );
    assert_eq!(
        hit(2400, 12., 3.),
        Some(AudioHandle::Gain),
        "24 points: unchanged"
    );
}

#[test]
fn handles_of_a_tiny_region_stay_reachable() {
    // 6 points wide: 600 frames at 100 per point.
    let tiny = at(24_000, 600);
    let w = w800();
    let a = ax(100., 0.);
    let hit = |r: &EventRow, x: f32, y: f32| hit_in(r, x, y, w);
    let left = a.x(24_000.);
    assert_eq!(hit(&tiny, left + 2., 50.), Some(AudioHandle::Start));
    assert_eq!(hit(&tiny, left + 4., 50.), Some(AudioHandle::End));
    assert_eq!(hit(&tiny, left - 3., 50.), Some(AudioHandle::Start));
    assert!(
        !g::handles(&tiny, &a, w)
            .iter()
            .any(|(h, _)| matches!(h, AudioHandle::FadeIn | AudioHandle::FadeOut))
    );
    assert_eq!(
        hit(&tiny, left + 3., 3.),
        Some(AudioHandle::Gain),
        "the band's top 6 points (final review M3)"
    );
    // 10 points wide (final review M3): below 16 points the gain band's
    // top 6 points come before the trim edges; below it, the edges.
    let ten = at(24_000, 1000);
    assert_eq!(hit(&ten, left + 5., 3.), Some(AudioHandle::Gain));
    assert_eq!(hit(&ten, left + 1., 5.5), Some(AudioHandle::Gain));
    assert_eq!(hit(&ten, left + 9., 0.), Some(AudioHandle::Gain));
    assert_eq!(
        hit(&ten, left + 2., 7.),
        Some(AudioHandle::Start),
        "the band's slack is the edges'"
    );
    assert_eq!(hit(&ten, left + 8., 7.), Some(AudioHandle::End));
    assert_eq!(hit(&ten, left + 2., 50.), Some(AudioHandle::Start));
    assert_eq!(hit(&ten, left + 8., 50.), Some(AudioHandle::End));
    assert_eq!(
        hit(&ten, left - 3., 3.),
        Some(AudioHandle::Start),
        "the edges' outer slack"
    );
    assert_eq!(hit(&ten, left + 13., 3.), Some(AudioHandle::End));
    assert_eq!(
        g::drawn(&ten, &a, w)
            .iter()
            .find(|(h, _)| *h == AudioHandle::Gain)
            .map(|(_, r)| r.width),
        Some(10.)
    );

    // 400 points wide.
    let wide = at(24_000, 40_000);
    let l = a.x(24_000.);
    assert_eq!(
        hit(&wide, l + 1., 2.),
        Some(AudioHandle::FadeIn),
        "the corner, not the gain band"
    );
    assert_eq!(hit(&wide, l + 200., 2.), Some(AudioHandle::Gain));
    assert_eq!(hit(&wide, l, 50.), Some(AudioHandle::Start));
    assert_eq!(hit(&wide, l + 400., 50.), Some(AudioHandle::End));
    assert_eq!(hit(&wide, l + 200., 70.), None);
    // The gain band: 6 drawn plus 4 slack.
    assert_eq!(hit(&wide, l + 200., 9.5), Some(AudioHandle::Gain));
    assert_eq!(hit(&wide, l + 200., 10.5), None);
    // The right side: the fade-out corner and the end edge's slack.
    assert_eq!(hit(&wide, l + 399., 2.), Some(AudioHandle::FadeOut));
    assert_eq!(hit(&wide, l + 403., 50.), Some(AudioHandle::End));
    assert_eq!(hit(&wide, l + 405., 50.), None);
    // 16 < width < 24: no fades, and the gain band keeps its width.
    let mid = at(24_000, 2000);
    assert_eq!(hit(&mid, l + 10., 2.), Some(AudioHandle::Gain));
    assert!(
        !g::handles(&mid, &a, w)
            .iter()
            .any(|(h, _)| *h == AudioHandle::FadeIn)
    );
    // Below `MIN_WIDTH` the band is drawn across the whole region (Task 3 re-review M1).
    assert_eq!(
        g::drawn(&mid, &a, w)
            .iter()
            .find(|(h, _)| *h == AudioHandle::Gain)
            .map(|(_, r)| r.width),
        Some(20.)
    );
    // Fades that meet: both corners stay reachable.
    let met = region_with(20_000, 20_000, 0., 24_000, 40_000);
    assert_eq!(hit(&met, l + 199., 2.), Some(AudioHandle::FadeIn));
    assert_eq!(hit(&met, l + 201., 2.), Some(AudioHandle::FadeOut));
    // Each drawn rect lies inside its hit area.
    for r in [&tiny, &ten, &wide, &mid, &met] {
        let hits = g::handles(r, &a, w);
        for (h, d) in g::drawn(r, &a, w) {
            let Some((_, area)) = hits.iter().find(|(k, _)| *k == h) else {
                continue;
            };
            let centre = p(d.x + d.width / 2., d.y + d.height / 2.);
            assert!(area.contains(centre), "{h:?}");
            assert_eq!(area.intersection(&d), d.intersection(&w), "{h:?}");
        }
    }
    // I2: nothing reaches into the gutter or the ruler.
    let shifted = ax(100., 30_000.);
    assert_eq!(g::hit(p(30., 20.), &region(), &shifted, wave()), None);
    assert_eq!(
        g::hit(p(60., 20.), &region(), &shifted, wave()),
        Some(AudioHandle::Gain)
    );
    assert_eq!(g::hit(p(284., 16.), &region(), &axis(), wave()), None);
    // Clipped at the wave's right and bottom edges too (Task 3 re-review):
    // a wave 300 wide and 8 high, the 400-point region running past it.
    let low = rect(0., 0., 300., 8.);
    let clipped = g::handles(&wide, &a, low);
    assert!(
        clipped
            .iter()
            .all(|(_, r)| r.intersection(&low) == Some(*r))
    );
    let find = |h: AudioHandle| clipped.iter().find(|(k, _)| *k == h).map(|(_, r)| *r);
    assert_eq!(find(AudioHandle::Gain), Some(rect(240., 0., 60., 8.)));
    assert_eq!(find(AudioHandle::FadeIn), Some(rect(231., 0., 18., 8.)));
    assert!(find(AudioHandle::End).is_none() && find(AudioHandle::FadeOut).is_none());
}

#[test]
fn scale_marks_never_overlap() {
    let labels = |h: f32, amp: u32, ch: usize| -> Vec<String> {
        g::scale_marks(amp, ch, rect(0., 0., 500., h))
            .into_iter()
            .map(|m| m.label)
            .collect()
    };
    let inf = format!("{MINUS}\u{221E}");
    assert_eq!(labels(40., 1, 1), vec!["0".to_string(), inf.clone()]);
    let mut tall = vec!["0".to_string()];
    for db in [3, 6, 9, 12, 18, 24] {
        tall.push(format!("{MINUS}{db}"));
    }
    tall.push(inf);
    assert_eq!(labels(600., 1, 1), tall);
    assert!(!labels(600., 2, 1).contains(&"0".to_string()));
    for amp in g::AMPLITUDES {
        for h in [40_f32, 120., 600.] {
            for ch in [1_usize, 2] {
                let w = rect(0., 5., 500., h);
                let marks = g::scale_marks(amp, ch, w);
                let band = h / ch as f32;
                for k in 0..ch {
                    let lo = w.y + band * k as f32;
                    let in_band: Vec<_> = marks
                        .iter()
                        .filter(|m| m.y >= lo - TOL && m.y < lo + band - TOL)
                        .collect();
                    assert!(!in_band.is_empty());
                    for m in &in_band {
                        assert!(m.y <= lo + band / 2. + TOL);
                    }
                    for pair in in_band.windows(2) {
                        assert!(
                            pair[1].y - pair[0].y >= g::MIN_MARK_GAP - TOL,
                            "amp {amp} h {h} ch {ch}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn ruler_marks_are_even_and_labelled() {
    let a = ax(100., 0.);
    let marks = g::ruler_marks(&a, 600., 48_000);
    assert_eq!(marks.len(), 7);
    for (i, m) in marks.iter().enumerate() {
        assert!((m.x - i as f32 * 96.).abs() < TOL, "{i}: {}", m.x);
    }
    assert_eq!(marks[0].label, "0:00.000");
    assert_eq!(marks[1].label, "0:00.200");
    assert_eq!(marks[6].label, "0:01.200");
    assert!(g::ruler_marks(&a, 600., 0).is_empty());
    // Before the file's start there are no marks.
    let early = g::ruler_marks(&ax(100., -9600.), 600., 48_000);
    assert_eq!(early[0].label, "0:00.000");
    assert!((early[0].x - 96.).abs() < TOL);
    // Far zoom-out stays bounded.
    let far = g::ruler_marks(&ax(1e12, 0.), 600., 48_000);
    assert!(far.len() <= 1000);
}

#[test]
fn waveform_scales_by_envelope_and_amplitude() {
    let rows = OverviewRows {
        state: OverviewStateRow::Ready,
        channels: 1,
        columns: 4,
        min: vec![-0.5, -0.25, 0., -1.],
        max: vec![0.5, 0.25, 0., 1.],
    };
    let env = [0., 0.5, 1., 2.];
    let s = g::shaped(&rows, Some(&env), 2);
    assert_eq!(s.max, vec![0., 0.25, 0., 4.]);
    assert_eq!(s.min, vec![0., -0.25, 0., -4.]);
    assert_eq!(g::clip_columns(&rows, &env, None), vec![3]);
    let bad = g::shaped(&rows, Some(&[1., 1., 1.]), 2);
    assert_eq!(bad.columns, 4);
    assert_eq!(bad.max, vec![0.; 4]);
    assert_eq!(bad.min, vec![0.; 4]);
    let plain = g::shaped(&rows, None, 4);
    assert_eq!(plain.max, vec![2., 1., 0., 4.]);
    let stereo = OverviewRows {
        state: OverviewStateRow::Ready,
        channels: 2,
        columns: 2,
        min: vec![-1., -1., -0.5, -0.5],
        max: vec![1., 1., 0.5, 0.5],
    };
    let st = g::shaped(&stereo, Some(&[2., 0.5]), 1);
    assert_eq!(st.max, vec![2., 0.5, 1., 0.25]);
    assert_eq!(st.min, vec![-2., -0.5, -1., -0.25]);
    assert_eq!(g::clip_columns(&stereo, &[2., 0.5], None), vec![0]);
    // Per band (Task 6 review M3): only the channel that clips.
    assert_eq!(g::clip_columns(&stereo, &[2., 0.5], Some(0)), vec![0]);
    assert!(g::clip_columns(&stereo, &[2., 0.5], Some(1)).is_empty());
    let right = OverviewRows {
        state: OverviewStateRow::Ready,
        channels: 2,
        columns: 2,
        min: vec![-0.5, -0.5, -1., -1.],
        max: vec![0.5, 0.5, 1., 1.],
    };
    assert!(g::clip_columns(&right, &[2., 0.5], Some(0)).is_empty());
    assert_eq!(g::clip_columns(&right, &[2., 0.5], Some(1)), vec![0]);
    assert!(g::clip_columns(&right, &[2., 0.5], Some(2)).is_empty());
    let line = g::envelope_line(&[0., 1.], 1, 0, 1, rect(0., 0., 10., 100.));
    assert_eq!(line, vec![p(2.5, 50.), p(7.5, 0.)]);
    let second = g::envelope_line(&[0.5, f32::NAN, 4.], 1, 1, 2, rect(0., 0., 9., 100.));
    assert_eq!(second, vec![p(1.5, 62.5), p(4.5, 75.), p(7.5, 50.)]);
    assert!(g::envelope_line(&[1.], 1, 2, 2, rect(0., 0., 9., 9.)).is_empty());
}

#[test]
fn columns_never_exceed_the_core_limit() {
    assert_eq!(g::columns(0.), 1);
    assert_eq!(g::columns(-5.), 1);
    assert_eq!(g::columns(f32::NAN), 1);
    assert_eq!(g::columns(600.2), 601);
    assert_eq!(g::columns(1e9), 8192);
}

#[test]
fn span_stays_inside_the_file() {
    let span = |origin: f64, fpp: f64, m: u64| g::span(&ax(fpp, origin), 600., m);
    let a = span(-26_400., 88., MEDIA).unwrap();
    assert_eq!((a.from, a.to, a.x, a.width), (0, 26_400, 300., 300.));
    let b = span(90_000., 88., MEDIA).unwrap();
    assert_eq!((b.from, b.to, b.x), (90_000, 96_000, 0.));
    assert!((b.width - 68.18).abs() < 0.01);
    assert_eq!(span(100_000., 88., MEDIA), None);
    assert_eq!(span(0., 88., 0), None);
    assert_eq!(span(f64::NAN, 88., MEDIA), None);
    assert_eq!(span(0., f64::NAN, MEDIA), None);
    assert_eq!(span(-1e300, 88., MEDIA), None);
    assert_eq!(span(1e300, 88., MEDIA), None);
    // M3: scrolling or zooming a NaN-origin axis leaves a finite one (it no longer stays NaN).
    let nan = ax(88., f64::NAN);
    for repaired in [
        nan.scrolled(f32::NAN, 600., MEDIA),
        nan.zoomed(2., f32::NAN, 600., MEDIA),
    ] {
        assert!(repaired.origin_frame.is_finite() && repaired.frames_per_point.is_finite());
        assert!(g::span(&repaired, 600., MEDIA).is_some());
    }
    assert_eq!(g::span(&FrameAxis::default(), f32::INFINITY, MEDIA), None);
}

/// Plan 6c Task 6: the crossfade's X corner, at the fade in's end.
#[test]
fn crossfade_corner_in_the_audio_editor() {
    let w = w800();
    let a = ax(100., 0.);
    let hit = |r: &EventRow, x: f32, y: f32| hit_in(r, x, y, w);
    let mut r = region_with(10_000, 5_000, 0., 24_000, 40_000);
    r.crossfade = true;
    r.overlap_frames = 20_000;
    let l = a.x(24_000.);
    let drawn = g::drawn(&r, &a, w);
    assert_eq!(
        drawn.iter().map(|(h, _)| *h).collect::<Vec<_>>(),
        vec![
            AudioHandle::Crossfade,
            AudioHandle::FadeOut,
            AudioHandle::Start,
            AudioHandle::End,
            AudioHandle::Gain
        ]
    );
    let first = drawn[0].1;
    assert!((first.x + first.width / 2. - (l + 100.)).abs() < TOL);
    assert_eq!(hit(&r, l + 100., 2.), Some(AudioHandle::Crossfade));
    assert_eq!(AudioHandle::Crossfade.label(), "Crossfade");
    assert_eq!(
        AudioHandle::Crossfade.region_handle(),
        Some(RegionHandle::Crossfade)
    );
    assert_eq!(
        g::target(
            &r,
            AudioHandle::Crossfade,
            1_000.,
            0.,
            false,
            &a,
            MEDIA,
            0,
            w,
            &identity
        ),
        Some(EditCommand::Audio {
            edit: AudioEdit::Crossfade {
                event: 4,
                length: CrossfadeLengthRow::Frames { frames: 20_000 },
                shape: FadeShapeRow::Linear,
            }
        })
    );
    // The crossfade and the fade out meet: the nearer corner wins, and
    // at a tie the side of the press, as for the fade in.
    let mut met = region_with(20_000, 20_000, 0., 24_000, 40_000);
    met.crossfade = true;
    met.overlap_frames = 30_000;
    assert_eq!(hit(&met, l + 199., 2.), Some(AudioHandle::Crossfade));
    assert_eq!(hit(&met, l + 201., 2.), Some(AudioHandle::FadeOut));
    assert_eq!(hit(&met, l + 197., 2.), Some(AudioHandle::Crossfade));
    assert_eq!(hit(&met, l + 203., 2.), Some(AudioHandle::FadeOut));
    // Unflagged: the fade in, as before.
    assert_eq!(
        g::drawn(&region_with(10_000, 0, 0., 24_000, 40_000), &a, w)[0].0,
        AudioHandle::FadeIn
    );
}

// MARK: FrameAxisTests

const WIDTH: f32 = 600.;

fn fitted() -> FrameAxis {
    FrameAxis::fit(24_000, 48_000, WIDTH, MEDIA)
}

#[test]
fn zoom_stays_in_range() {
    let mut a = fitted();
    for _ in 0..10 {
        a = a.zoomed(1000., 300., WIDTH, MEDIA);
    }
    assert_eq!(a.frames_per_point, 1.);
    for _ in 0..10 {
        a = a.zoomed(0.001, 300., WIDTH, MEDIA);
    }
    assert_eq!(
        a.frames_per_point,
        FrameAxis::max_frames_per_point(MEDIA, WIDTH)
    );
    assert_eq!(a.frames_per_point, 320.);
    let start = fitted();
    for bad in [f64::NAN, 0., -2., f64::INFINITY] {
        assert_eq!(start.zoomed(bad, 300., WIDTH, MEDIA), start);
    }
}

#[test]
fn fit_shows_the_region_with_margins() {
    let a = fitted();
    assert_eq!(a.frames_per_point, 88.);
    assert_eq!(a.origin_frame, 21_600.);
    assert!((a.x(24_000.) - 27.27).abs() < 0.01);
    assert!((a.x(72_000.) - 572.73).abs() < 0.01);
    let tiny = FrameAxis::fit(10, 1, WIDTH, MEDIA);
    assert_eq!(tiny.frames_per_point, 1.);
    assert_eq!(tiny.origin_frame, 9.);
}

#[test]
fn zoom_keeps_the_frame_under_the_pointer() {
    let before = fitted();
    let after = before.zoomed(2., 200., WIDTH, MEDIA);
    assert!((before.frame_at(200.) - after.frame_at(200.)).abs() < 1e-9);
    assert_eq!(after.frames_per_point, 44.);
}

#[test]
fn scroll_stops_at_the_file_edges() {
    let a = fitted();
    assert_eq!(a.scrolled(-1e9, WIDTH, MEDIA).origin_frame, -300. * 88.);
    assert_eq!(
        a.scrolled(1e9, WIDTH, MEDIA).origin_frame,
        96_000. - 300. * 88.
    );
}

// MARK: Added

#[test]
fn the_fit_shows_the_region_and_a_margin() {
    assert_eq!(
        FrameAxis::fit(24_000, 48_000, 600., 96_000),
        FrameAxis {
            frames_per_point: 88.,
            origin_frame: 21_600.,
        }
    );
    assert_eq!(
        FrameAxis::default(),
        FrameAxis {
            frames_per_point: 512.,
            origin_frame: 0.,
        }
    );
    assert_eq!(FrameAxis::MIN_FRAMES_PER_POINT, 1.);
}

#[test]
fn shape_commands_keep_the_length() {
    let mut r = region_with(10_000, 5_000, 0., 24_000, 40_000);
    r.crossfade = true;
    r.overlap_frames = 20_000;
    assert_eq!(
        rh::shape_command(&r, RegionHandle::Crossfade, FadeShapeRow::SCurve),
        Some(EditCommand::Audio {
            edit: AudioEdit::Crossfade {
                event: 4,
                length: CrossfadeLengthRow::Frames { frames: 10_000 },
                shape: FadeShapeRow::SCurve,
            }
        })
    );
    assert_eq!(
        rh::shape_command(&r, RegionHandle::Crossfade, FadeShapeRow::Linear),
        None
    );
    // A zero-length crossfade is sent as 1 frame.
    let mut z = r.clone();
    z.fade_in.length = 0;
    assert_eq!(
        rh::shape_command(&z, RegionHandle::Crossfade, FadeShapeRow::EqualPower),
        Some(EditCommand::Audio {
            edit: AudioEdit::Crossfade {
                event: 4,
                length: CrossfadeLengthRow::Frames { frames: 1 },
                shape: FadeShapeRow::EqualPower,
            }
        })
    );
    // Fades keep their lengths and the other fade.
    assert_eq!(
        rh::shape_command(&r, RegionHandle::FadeOut, FadeShapeRow::Linear),
        Some(EditCommand::Audio {
            edit: AudioEdit::SetFades {
                event: 4,
                fade_in: r.fade_in,
                fade_out: FadeRow {
                    length: 5_000,
                    shape: FadeShapeRow::Linear,
                },
            }
        })
    );
    assert_eq!(
        rh::shape_command(&r, RegionHandle::FadeIn, FadeShapeRow::Exponential),
        Some(EditCommand::Audio {
            edit: AudioEdit::SetFades {
                event: 4,
                fade_in: FadeRow {
                    length: 10_000,
                    shape: FadeShapeRow::Exponential,
                },
                fade_out: r.fade_out,
            }
        })
    );
    assert_eq!(
        rh::shape_command(&r, RegionHandle::FadeOut, FadeShapeRow::EqualPower),
        None
    );
    assert_eq!(
        rh::shape_command(&r, RegionHandle::Gain, FadeShapeRow::SCurve),
        None
    );
}

#[test]
fn the_fade_area_finds_its_fade() {
    // 400 points: the fade in ends at 100, the fade out starts at 350.
    let mut r = region_with(10_000, 5_000, 0., 24_000, 40_000);
    let box_ = rect(0., 0., 400., 40.);
    assert_eq!(
        rh::fade_area(p(50., 10.), &r, box_),
        Some(RegionHandle::FadeIn)
    );
    assert_eq!(
        rh::fade_area(p(100., 10.), &r, box_),
        Some(RegionHandle::FadeIn)
    );
    assert_eq!(rh::fade_area(p(200., 10.), &r, box_), None);
    assert_eq!(
        rh::fade_area(p(350., 10.), &r, box_),
        Some(RegionHandle::FadeOut)
    );
    assert_eq!(
        rh::fade_area(p(399., 10.), &r, box_),
        Some(RegionHandle::FadeOut)
    );
    // Outside the region: nothing.
    assert_eq!(rh::fade_area(p(-1., 10.), &r, box_), None);
    assert_eq!(rh::fade_area(p(50., 40.), &r, box_), None);
    r.crossfade = true;
    assert_eq!(
        rh::fade_area(p(50., 10.), &r, box_),
        Some(RegionHandle::Crossfade)
    );
    // No length, no area.
    let none = region_with(0, 0, 0., 24_000, 40_000);
    assert_eq!(rh::fade_area(p(0., 10.), &none, box_), None);
    assert_eq!(rh::fade_area(p(399., 10.), &none, box_), None);
}

#[test]
fn the_names_and_constants_match_swift() {
    assert_eq!(
        rh::FADE_SHAPES.map(|(_, n)| n),
        ["Linear", "Equal Power", "Exponential", "S-Curve"]
    );
    assert_eq!(
        rh::FADE_SHAPES.map(|(s, _)| s),
        [
            FadeShapeRow::Linear,
            FadeShapeRow::EqualPower,
            FadeShapeRow::Exponential,
            FadeShapeRow::SCurve
        ]
    );
    assert_eq!(rh::handle_label(RegionHandle::FadeIn), "Fade In");
    assert_eq!(rh::handle_label(RegionHandle::FadeOut), "Fade Out");
    assert_eq!(rh::handle_label(RegionHandle::Gain), "Region Gain");
    assert_eq!(rh::handle_label(RegionHandle::Crossfade), "Crossfade");
    assert_eq!(
        (rh::MIN_WIDTH, rh::DB_PER_POINT, rh::FINE_DB_PER_POINT),
        (24., 0.25, 0.05)
    );
    let all = [
        AudioHandle::Gain,
        AudioHandle::FadeIn,
        AudioHandle::FadeOut,
        AudioHandle::Start,
        AudioHandle::End,
        AudioHandle::Crossfade,
    ];
    assert_eq!(
        all.map(AudioHandle::label),
        [
            "Region Gain",
            "Fade In",
            "Fade Out",
            "Trim Start",
            "Trim End",
            "Crossfade"
        ]
    );
    assert_eq!(
        all.map(AudioHandle::a11y_label),
        [
            "Gain Handle",
            "Fade In Handle",
            "Fade Out Handle",
            "Start Handle",
            "End Handle",
            "Crossfade Handle"
        ]
    );
    assert_eq!(
        all.map(AudioHandle::region_handle),
        [
            Some(RegionHandle::Gain),
            Some(RegionHandle::FadeIn),
            Some(RegionHandle::FadeOut),
            None,
            None,
            Some(RegionHandle::Crossfade)
        ]
    );
    assert_eq!(
        (g::SCALE_WIDTH, g::RULER_HEIGHT, g::GAIN_BAND, g::GAIN_SLACK),
        (44., 18., 6., 4.)
    );
    assert_eq!(
        (g::CORNER_SIZE, g::EDGE_WIDTH, g::SLACK, g::MIN_MARK_GAP),
        (10., 8., 4., 12.)
    );
    assert_eq!(g::AMPLITUDES, [1, 2, 4, 8, 16]);
    assert_eq!(g::MAX_COLUMNS, 8192);
    assert_eq!(
        g::wave_rect(rect(10., 20., 300., 200.)),
        rect(54., 38., 256., 182.)
    );
    assert_eq!(g::wave_rect(rect(0., 0., 10., 10.)), rect(44., 18., 0., 0.));
}

#[test]
fn region_math_follows_swift() {
    // The crossfade room: the overlap within what the fade out leaves.
    let mut r = region_with(0, 5_000, 0., 24_000, 40_000);
    r.overlap_frames = 50_000;
    assert_eq!(rh::crossfade_room(&r), 35_000);
    r.overlap_frames = 20_000;
    assert_eq!(rh::crossfade_room(&r), 20_000);
    r.fade_out.length = 60_000;
    assert_eq!(rh::crossfade_room(&r), 0);
    // The readout: whole ms at the rate.
    let mut x = region_with(10_000, 5_000, 0., 24_000, 48_000);
    x.crossfade = true;
    x.overlap_frames = 30_000;
    let bx = rect(0., 0., 480., 40.);
    assert_eq!(rh::crossfade_readout(&x, 200., bx, 48_000), "625 ms");
    assert_eq!(rh::crossfade_readout(&x, -1e9, bx, 48_000), "0 ms");
    assert_eq!(
        AudioEditorEntry::fade_text(30_000, 48_000),
        rh::crossfade_readout(&x, f32::INFINITY, bx, 48_000)
    );
    // The gain: tenths of a dB within −144…+24; NaN is no move.
    let gr = region_with(0, 0, 3., 24_000, 48_000);
    assert_eq!(rh::gain(&gr, -1e9, false), 24.);
    assert_eq!(rh::gain(&gr, 1.3, false), 2.7);
    assert_eq!(rh::gain(&gr, f32::NAN, false), 3.);
    assert_eq!(rh::gain_command(&gr, 0., false), None);
    // A NaN stored gain gives the floor, never a NaN edit.
    assert_eq!(
        rh::gain(&region_with(0, 0, f32::NAN, 0, 100), 1., false),
        -144.
    );
    assert_eq!(rh::reset_gain(&gr), Some(gain_cmd(0.)));
    assert_eq!(rh::reset_gain(&region()), None);
}

// MARK: Edges

#[test]
fn edge_values_never_panic() {
    let huge = region_with(i64::MAX, i64::MAX, 0., u64::MAX, u64::MAX);
    let zero = at(24_000, 0);
    let negative = region_with(-5, i64::MIN, f32::NAN, 0, 100);
    let bad_axes = [
        ax(f64::NAN, f64::NAN),
        ax(0., 0.),
        ax(-1., 0.),
        ax(f64::INFINITY, f64::NEG_INFINITY),
        ax(1e-300, 1e300),
        ax(1e300, -1e300),
    ];
    let waves = [
        wave(),
        rect(0., 0., -50., -10.),
        rect(f32::NAN, 0., f32::INFINITY, f32::NAN),
        rect(0., 0., 0., 0.),
    ];
    let dxs = [
        0.,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
    ];
    let handles = [
        AudioHandle::Gain,
        AudioHandle::FadeIn,
        AudioHandle::FadeOut,
        AudioHandle::Start,
        AudioHandle::End,
        AudioHandle::Crossfade,
    ];
    let wild = |_: u64| u64::MAX;
    for r in [&huge, &zero, &negative, &region()] {
        for a in bad_axes.iter().chain([&axis()]) {
            for w in waves {
                let _ = g::region_rect(r, a, w);
                let _ = g::drawn(r, a, w);
                let _ = g::handles(r, a, w);
                for pt in [p(0., 0.), p(f32::NAN, f32::NAN), p(1e30, -1e30)] {
                    let _ = g::hit(pt, r, a, w);
                    let _ = rh::fade_area(pt, r, w);
                }
                for &dx in &dxs {
                    for h in handles {
                        let _ = g::target(r, h, dx, dx, true, a, u64::MAX, u64::MAX, w, &wild);
                        let _ = g::target(r, h, dx, dx, false, a, 0, 0, w, &identity);
                        let _ = g::trim_command(
                            r,
                            h,
                            dx,
                            a.frames_per_point,
                            u64::MAX,
                            u64::MAX,
                            &wild,
                        );
                    }
                    for rh_ in [
                        RegionHandle::FadeIn,
                        RegionHandle::FadeOut,
                        RegionHandle::Gain,
                        RegionHandle::Crossfade,
                    ] {
                        let _ = rh::fades(r, rh_, dx, w);
                        let _ = rh::fade_command(r, rh_, dx, w);
                        let _ = rh::shape_command(r, rh_, FadeShapeRow::SCurve);
                    }
                    let _ = rh::crossfade_readout(r, dx, w, 48_000);
                    let _ = rh::crossfade_readout(r, dx, w, 0);
                    let _ = rh::gain(r, dx, true);
                }
                let _ = rh::crossfade_room(r);
                let _ = g::scale_marks(16, 2, w);
                let _ = g::envelope_line(&[1., f32::NAN], u32::MAX, 0, 1, w);
            }
            for width in [0., -1., f32::NAN, f32::INFINITY, 1e30] {
                let _ = g::ruler_marks(a, width, 48_000);
                let _ = g::span(a, width, u64::MAX);
                let _ = g::columns(width);
                for media in [0, 1, u64::MAX] {
                    for &dx in &dxs {
                        for z in [f64::NAN, 0., -1., 1e300, 1e-300, 2.] {
                            let out = a.zoomed(z, dx, width, media);
                            if z.is_finite() && z > 0. {
                                assert!(out.frames_per_point.is_finite());
                                assert!(out.origin_frame.is_finite());
                            }
                        }
                        let s = a.scrolled(dx, width, media);
                        assert!(s.frames_per_point.is_finite() && s.frames_per_point > 0.);
                        assert!(s.origin_frame.is_finite());
                        let _ = a.x(f64::MAX);
                        let _ = a.frame_at(dx);
                    }
                    let f = FrameAxis::fit(u64::MAX, u64::MAX, width, media);
                    assert!(f.frames_per_point.is_finite() && f.origin_frame.is_finite());
                    let _ = FrameAxis::max_frames_per_point(media, width);
                }
            }
        }
    }
    // Absurd channel counts are bounded by the overview's own limit.
    assert!(g::scale_marks(u32::MAX, usize::MAX, wave()).len() <= usize::from(u16::MAX));
    // The crossfade at its room's top and a fade at i64::MAX.
    assert_eq!(
        rh::fades(&huge, RegionHandle::FadeIn, f32::MAX, rect(0., 0., 1., 1.)).0,
        0
    );
    let mut long = region_with(i64::MAX - 1, 0, 0., 0, u64::MAX);
    long.overlap_frames = u64::MAX;
    let (fi, _) = rh::fades(
        &long,
        RegionHandle::Crossfade,
        f32::MAX,
        rect(0., 0., 1., 1.),
    );
    assert_eq!(fi, i64::MAX);
    // A zero-length region has no handles and no trims.
    assert!(g::drawn(&zero, &axis(), wave()).is_empty());
    assert_eq!(
        g::trim_command(&zero, AudioHandle::Start, 10., 100., MEDIA, 0, &identity),
        None
    );
    // Shaped rows with no columns, and mismatched rows, stay their shape.
    let empty = OverviewRows {
        state: OverviewStateRow::Pending,
        channels: 2,
        columns: 0,
        min: vec![],
        max: vec![],
    };
    assert!(g::shaped(&empty, Some(&[]), 2).max.is_empty());
    assert!(g::clip_columns(&empty, &[], None).is_empty());
    let short = OverviewRows {
        state: OverviewStateRow::Ready,
        channels: u16::MAX,
        columns: u32::MAX,
        min: vec![1.],
        max: vec![1.],
    };
    assert!(g::clip_columns(&short, &[2.], None).is_empty());
    let _ = g::shaped(&short, None, 1);
}

#[test]
fn the_span_reports_its_columns() {
    let s = g::span(&ax(88., -26_400.), 600., MEDIA).unwrap();
    assert_eq!(
        s,
        FrameSpan {
            from: 0,
            to: 26_400,
            x: 300.,
            width: 300.,
            columns: 300,
        }
    );
}
