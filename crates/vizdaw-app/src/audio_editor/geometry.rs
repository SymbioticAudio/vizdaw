//! The Audio Editor's layout, hits and drag targets (plan 7c Rulings 3, 6
//! and 8; `E/AudioEditorGeometry.swift`). Pure. `wave` is the waveform
//! rect; the axis's `x` is relative to its left edge. Points are `f32`, as
//! in `arrangement::Rect`; frames are `f64` until they become integers.

use vizdaw_ffi::edit::{AudioEdit, EditCommand};
use vizdaw_ffi::events::EventRow;
use vizdaw_ffi::overviews::OverviewRows;

use super::FrameAxis;
use super::handles::{self, RegionHandle};
use crate::arrangement::{Point, Rect};
use crate::transport::format_time;

/// The parts of the Audio Editor's canvas a press can grab (plan 7c
/// Ruling 6). `Crossfade` is a crossfaded region's fade-in corner (plan 6c).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioHandle {
    Gain,
    FadeIn,
    FadeOut,
    Start,
    End,
    Crossfade,
}

impl AudioHandle {
    /// The arrangement's handle type; `None` for the trim edges.
    pub fn region_handle(self) -> Option<RegionHandle> {
        match self {
            AudioHandle::Gain => Some(RegionHandle::Gain),
            AudioHandle::FadeIn => Some(RegionHandle::FadeIn),
            AudioHandle::FadeOut => Some(RegionHandle::FadeOut),
            AudioHandle::Crossfade => Some(RegionHandle::Crossfade),
            AudioHandle::Start | AudioHandle::End => None,
        }
    }

    /// The gesture's (and undo step's) name
    /// (`E/AudioEditorGeometry.swift:137-146`).
    pub fn label(self) -> &'static str {
        match self {
            AudioHandle::Gain => "Region Gain",
            AudioHandle::FadeIn => "Fade In",
            AudioHandle::FadeOut => "Fade Out",
            AudioHandle::Start => "Trim Start",
            AudioHandle::End => "Trim End",
            AudioHandle::Crossfade => "Crossfade",
        }
    }

    /// The handle's accessibility label (`E/AudioEditorCanvas.swift:522-531`).
    pub fn a11y_label(self) -> &'static str {
        match self {
            AudioHandle::FadeIn => "Fade In Handle",
            AudioHandle::FadeOut => "Fade Out Handle",
            AudioHandle::Start => "Start Handle",
            AudioHandle::End => "End Handle",
            AudioHandle::Gain => "Gain Handle",
            AudioHandle::Crossfade => "Crossfade Handle",
        }
    }
}

// `E/AudioEditorGeometry.swift:39-49`.
pub const SCALE_WIDTH: f32 = 44.;
pub const RULER_HEIGHT: f32 = 18.;
pub const GAIN_BAND: f32 = 6.;
pub const GAIN_SLACK: f32 = 4.;
pub const CORNER_SIZE: f32 = 10.;
pub const EDGE_WIDTH: f32 = 8.;
pub const SLACK: f32 = 4.;
pub const MIN_MARK_GAP: f32 = 12.;
pub const AMPLITUDES: [u32; 5] = [1, 2, 4, 8, 16];
/// The core's column limit for one envelope or overview request.
pub const MAX_COLUMNS: u32 = 8192;

/// U+2212 (`E/AudioEditorGeometry.swift:51`).
const MINUS: &str = "\u{2212}";

/// The most channel bands the level scale lays out (an overview's
/// `channels` is a `u16`).
const MAX_BANDS: usize = u16::MAX as usize;

fn mid_x(r: &Rect) -> f32 {
    r.x + r.width / 2.
}

/// The canvas minus the ruler at the top and the gutter at the left.
pub fn wave_rect(bounds: Rect) -> Rect {
    Rect {
        x: bounds.x + SCALE_WIDTH,
        y: bounds.y + RULER_HEIGHT,
        width: (bounds.width - SCALE_WIDTH).max(0.),
        height: (bounds.height - RULER_HEIGHT).max(0.),
    }
}

/// The region's rectangle: its media frames on the axis, the wave's full
/// height.
pub fn region_rect(r: &EventRow, axis: &FrameAxis, wave: Rect) -> Rect {
    let x0 = wave.x + axis.x(r.source_offset as f64);
    let x1 = wave.x + axis.x(r.source_offset as f64 + r.frames as f64);
    Rect {
        x: x0,
        y: wave.y,
        width: (x1 - x0).max(0.),
        height: wave.height,
    }
}

/// The drawn handles, in hit order (except below `2 × EDGE_WIDTH`: see
/// [`handles`]): the fade corners (only when the region is at least
/// `handles::MIN_WIDTH` wide; a crossfade's fade-in corner is
/// `Crossfade`), the trim edges (`min(EDGE_WIDTH, width / 2)` wide, the
/// wave's full height) and the gain band along the top. Not clipped.
pub fn drawn(r: &EventRow, axis: &FrameAxis, wave: Rect) -> Vec<(AudioHandle, Rect)> {
    let rect = region_rect(r, axis, wave);
    if !(rect.width.is_finite() && rect.x.is_finite() && rect.width > 0.) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(5);
    if rect.width >= handles::MIN_WIDTH {
        let first = if r.crossfade {
            AudioHandle::Crossfade
        } else {
            AudioHandle::FadeIn
        };
        let [fade_in, fade_out] = handles::corner_rects(r, rect, CORNER_SIZE);
        out.push((first, fade_in));
        out.push((AudioHandle::FadeOut, fade_out));
    }
    let edge = EDGE_WIDTH.min(rect.width / 2.);
    out.push((
        AudioHandle::Start,
        Rect {
            width: edge,
            ..rect
        },
    ));
    out.push((
        AudioHandle::End,
        Rect {
            x: rect.max_x() - edge,
            width: edge,
            ..rect
        },
    ));
    out.push((
        AudioHandle::Gain,
        Rect {
            height: GAIN_BAND,
            ..rect
        },
    ));
    out
}

/// The hit areas, in hit order: each drawn rect plus its slack (corners
/// all round, edges outward, the band below), clipped to `wave`. Below
/// `2 × EDGE_WIDTH` the edges would cover the whole region, so the gain
/// band's drawn rect (no slack) comes first (final review M3: every
/// handle of a tiny region stays reachable).
pub fn handles(r: &EventRow, axis: &FrameAxis, wave: Rect) -> Vec<(AudioHandle, Rect)> {
    let d = drawn(r, axis, wave);
    let narrow = region_rect(r, axis, wave).width <= 2. * EDGE_WIDTH;
    let ordered: Vec<(AudioHandle, Rect)> = if narrow {
        let (gain, rest): (Vec<_>, Vec<_>) =
            d.into_iter().partition(|(h, _)| *h == AudioHandle::Gain);
        gain.into_iter().chain(rest).collect()
    } else {
        d
    };
    ordered
        .into_iter()
        .filter_map(|(h, d)| {
            let area = match h {
                AudioHandle::FadeIn | AudioHandle::FadeOut | AudioHandle::Crossfade => {
                    d.outset(SLACK)
                }
                AudioHandle::Start => Rect {
                    x: d.x - SLACK,
                    width: d.width + SLACK,
                    ..d
                },
                AudioHandle::End => Rect {
                    width: d.width + SLACK,
                    ..d
                },
                AudioHandle::Gain if !narrow => Rect {
                    height: d.height + GAIN_SLACK,
                    ..d
                },
                AudioHandle::Gain => d,
            };
            area.intersection(&wave).map(|c| (h, c))
        })
        .collect()
}

/// What a press grabs. When both fade corners reach `p` (the fades meet),
/// the nearer corner wins, and at a tie the side of the press; a
/// crossfade's corner counts as the fade in's.
pub fn hit(p: Point, r: &EventRow, axis: &FrameAxis, wave: Rect) -> Option<AudioHandle> {
    let areas = handles(r, axis, wave);
    let first = areas.iter().find(|(_, a)| a.contains(p))?.0;
    if !matches!(first, AudioHandle::FadeIn | AudioHandle::Crossfade) {
        return Some(first);
    }
    let d = drawn(r, axis, wave);
    let fi = d.iter().find(|(h, _)| *h == first).map(|(_, r)| *r);
    let fo = d
        .iter()
        .find(|(h, _)| *h == AudioHandle::FadeOut)
        .map(|(_, r)| *r);
    let reaches_out = areas
        .iter()
        .any(|(h, a)| *h == AudioHandle::FadeOut && a.contains(p));
    let (Some(fi), Some(fo), true) = (fi, fo, reaches_out) else {
        return Some(first);
    };
    let d_in = (p.x - mid_x(&fi)).abs();
    let d_out = (p.x - mid_x(&fo)).abs();
    if d_in != d_out {
        return Some(if d_in < d_out {
            first
        } else {
            AudioHandle::FadeOut
        });
    }
    Some(if p.x < mid_x(&fi) {
        first
    } else {
        AudioHandle::FadeOut
    })
}

/// `E/AudioEditorGeometry.swift:141`.
const CLAMP_LIMIT: i64 = 1 << 60;

fn frames(v: u64) -> i64 {
    v.min(CLAMP_LIMIT as u64) as i64
}

/// A trim drag's full target (Ruling 6): `front` is held within
/// `−min(source_offset, start_room) … frames − 1`, `back` within
/// `min(0, −(media − offset − frames)) … frames − 1`. `snap` moves the
/// region's new start or end, in media frames, first (zero crossings,
/// plan release-fixes Task 7); the result is held to the same bounds.
/// `None`: not a trim handle, a non-finite `dx`, or no change.
pub fn trim_command(
    r: &EventRow,
    h: AudioHandle,
    dx: f32,
    frames_per_point: f64,
    media_frames: u64,
    start_room: u64,
    snap: &dyn Fn(u64) -> u64,
) -> Option<EditCommand> {
    if !(dx.is_finite() && frames_per_point.is_finite() && frames_per_point > 0.) {
        return None;
    }
    let raw = (f64::from(dx) * frames_per_point).round();
    let delta = raw.clamp(-1e15, 1e15) as i64;
    trim_frames(r, h, delta, media_frames, start_room, snap)
}

/// [`trim_command`] for a move of `delta` media frames (the arrangement's
/// edge trim converts its ticks to frames first, slice midi-regions Task
/// 10): the same bounds, snap and command.
pub fn trim_frames(
    r: &EventRow,
    h: AudioHandle,
    delta: i64,
    media_frames: u64,
    start_room: u64,
    snap: &dyn Fn(u64) -> u64,
) -> Option<EditCommand> {
    if r.frames == 0 {
        return None;
    }
    // As the drag's: within ±1e15 frames.
    let delta = delta.clamp(-1_000_000_000_000_000, 1_000_000_000_000_000);
    let len = frames(r.frames);
    let offset = frames(r.source_offset);
    let trim = |front_frames, back_frames| {
        Some(EditCommand::Audio {
            edit: AudioEdit::Trim {
                event: r.id,
                front_frames,
                back_frames,
            },
        })
    };
    match h {
        AudioHandle::Start => {
            let low = -offset.min(frames(start_room));
            let front = delta.max(low).min(len - 1);
            if front == 0 {
                return None;
            }
            // offset + front ≥ 0: `low` is at least −offset.
            let start = frames(snap((offset + front) as u64));
            let front = (start - offset).max(low).min(len - 1);
            if front == 0 { None } else { trim(front, 0) }
        }
        AudioHandle::End => {
            let tail = frames(media_frames) - offset - len;
            let low = 0.min(-tail);
            let back = (-delta).max(low).min(len - 1);
            if back == 0 {
                return None;
            }
            // offset + len − back ≥ 0: `back` is at least −tail.
            let end = frames(snap((offset + len - back) as u64));
            let back = (offset + len - end).max(low).min(len - 1);
            if back == 0 { None } else { trim(0, back) }
        }
        AudioHandle::Gain | AudioHandle::FadeIn | AudioHandle::FadeOut | AudioHandle::Crossfade => {
            None
        }
    }
}

/// A drag's full target, `dx`/`dy` points from the press (`None`: no
/// change).
#[allow(clippy::too_many_arguments)]
pub fn target(
    r: &EventRow,
    h: AudioHandle,
    dx: f32,
    dy: f32,
    fine: bool,
    axis: &FrameAxis,
    media_frames: u64,
    start_room: u64,
    wave: Rect,
    snap: &dyn Fn(u64) -> u64,
) -> Option<EditCommand> {
    match h {
        AudioHandle::Gain => {
            if !dy.is_finite() {
                return None;
            }
            handles::gain_command(r, dy, fine)
        }
        AudioHandle::FadeIn | AudioHandle::FadeOut | AudioHandle::Crossfade => {
            let rect = region_rect(r, axis, wave);
            let handle = h.region_handle()?;
            if !(dx.is_finite() && rect.width.is_finite() && rect.width > 0.) {
                return None;
            }
            // Beyond twice the region's width the fade is clamped anyway.
            let limit = rect.width * 2.;
            handles::fade_command(r, handle, dx.max(-limit).min(limit), rect)
        }
        AudioHandle::Start | AudioHandle::End => trim_command(
            r,
            h,
            dx,
            axis.frames_per_point,
            media_frames,
            start_room,
            snap,
        ),
    }
}

// MARK: Level scale

/// A level-scale mark: `y` in the canvas, its label.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelMark {
    pub y: f32,
    pub label: String,
}

/// `E/AudioEditorGeometry.swift:205-207`.
const CANDIDATES: [i32; 11] = [0, -3, -6, -9, -12, -18, -24, -30, -36, -48, -60];

/// Each channel's band, top half only (Ruling 8): the dB candidates that
/// fit under the band's top, at least `MIN_MARK_GAP` below the last kept
/// mark and above the centre, then "−∞" at the centre.
pub fn scale_marks(amplitude: u32, channels: usize, wave: Rect) -> Vec<LevelMark> {
    if channels < 1 || amplitude < 1 || !(wave.height > 0. && wave.height.is_finite()) {
        return Vec::new();
    }
    let channels = channels.min(MAX_BANDS);
    let gap = f64::from(MIN_MARK_GAP);
    let band = f64::from(wave.height) / channels as f64;
    let mut out = Vec::new();
    for k in 0..channels {
        let top = f64::from(wave.y) + band * k as f64;
        let centre = top + band / 2.;
        let mut last: Option<f64> = None;
        for db in CANDIDATES {
            let position = 10_f64.powf(f64::from(db) / 20.) * f64::from(amplitude);
            if position > 1. + 1e-9 {
                continue;
            }
            let y = centre - position.min(1.) * band / 2.;
            if last.is_some_and(|l| y < l + gap) {
                continue;
            }
            if centre - y < gap {
                continue;
            }
            last = Some(y);
            let label = if db == 0 {
                "0".to_string()
            } else {
                format!("{MINUS}{}", -db)
            };
            out.push(LevelMark { y: y as f32, label });
        }
        out.push(LevelMark {
            y: centre as f32,
            label: format!("{MINUS}\u{221E}"),
        });
    }
    out
}

// MARK: Ruler

/// A ruler mark: `x` in the canvas, its label.
#[derive(Debug, Clone, PartialEq)]
pub struct RulerMark {
    pub x: f32,
    pub label: String,
}

/// `E/AudioEditorGeometry.swift:232-234`.
const RULER_STEPS: [f64; 19] = [
    0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1., 2., 5., 10., 15., 30., 60., 120.,
    300., 600.,
];

/// The most marks one ruler lays out.
const MAX_RULER_MARKS: usize = 1000;

/// Marks at the smallest step at least 80 points apart, from the file's
/// start.
pub fn ruler_marks(axis: &FrameAxis, width: f32, sample_rate: u32) -> Vec<RulerMark> {
    let fpp = axis.frames_per_point;
    if !(sample_rate > 0
        && fpp.is_finite()
        && fpp > 0.
        && axis.origin_frame.is_finite()
        && width.is_finite()
        && width > 0.)
    {
        return Vec::new();
    }
    let rate = f64::from(sample_rate);
    let points_per_second = rate / fpp;
    let step = RULER_STEPS
        .into_iter()
        .find(|s| s * points_per_second >= 80.)
        .unwrap_or(RULER_STEPS[RULER_STEPS.len() - 1]);
    let first = (axis.origin_frame / rate / step).ceil().max(0.);
    if first >= 1e12 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut k = first;
    while out.len() < MAX_RULER_MARKS {
        let seconds = k * step;
        let x = axis.x(seconds * rate);
        if x > width {
            break;
        }
        out.push(RulerMark {
            x,
            label: format_time(seconds),
        });
        k += 1.;
    }
    out
}

// MARK: Visible span

/// One column per point, from 1 to the core's limit.
pub fn columns(width: f32) -> u32 {
    if !(width.is_finite() && width > 0.) {
        return 1;
    }
    f64::from(width).ceil().min(f64::from(MAX_COLUMNS)) as u32
}

/// The visible in-file frames, with their x offset and width in the wave.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSpan {
    pub from: u64,
    pub to: u64,
    pub x: f32,
    pub width: f32,
    pub columns: u32,
}

/// The in-file part of what the axis shows, clamped to `[0, media_frames]`
/// as `f64`s before any conversion. `None` when empty or not finite.
pub fn span(axis: &FrameAxis, width: f32, media_frames: u64) -> Option<FrameSpan> {
    let fpp = axis.frames_per_point;
    let origin = axis.origin_frame;
    if !(fpp.is_finite()
        && fpp > 0.
        && origin.is_finite()
        && width.is_finite()
        && width > 0.
        && media_frames > 0)
    {
        return None;
    }
    let end = origin + f64::from(width) * fpp;
    if !end.is_finite() {
        return None;
    }
    let media = media_frames as f64;
    let lo = origin.max(0.).min(media).floor();
    let hi = end.max(0.).min(media).ceil();
    if hi <= lo {
        return None;
    }
    let w = ((hi - lo) / fpp) as f32;
    Some(FrameSpan {
        from: lo as u64,
        to: hi.min(media) as u64,
        x: ((lo - origin) / fpp) as f32,
        width: w,
        columns: columns(w),
    })
}

// MARK: Waveform

/// The rows scaled by `amplitude` and, per column, by the envelope. An
/// envelope that is not one value per column gives silent rows of the
/// same shape; a non-finite value counts as silence.
pub fn shaped(rows: &OverviewRows, envelope: Option<&[f32]>, amplitude: u32) -> OverviewRows {
    let n = rows.columns as usize;
    let ch = usize::from(rows.channels);
    let mut out = rows.clone();
    if let Some(env) = envelope {
        let need = n.saturating_mul(ch);
        if env.len() != n || rows.min.len() < need || rows.max.len() < need {
            // Swift's silent rows of `n × ch` values; never more than the
            // core's limits allow.
            let silent = need.min(MAX_COLUMNS as usize * MAX_BANDS);
            out.min = vec![0.; silent];
            out.max = vec![0.; silent];
            return out;
        }
    }
    let a = amplitude.max(1) as f32;
    let scale = |values: &[f32]| -> Vec<f32> {
        values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let e = match envelope {
                    Some(env) if n > 0 => {
                        let e = env[i % n];
                        if e.is_finite() { e } else { 0. }
                    }
                    _ => 1.,
                };
                v * e * a
            })
            .collect()
    };
    out.min = scale(&rows.min);
    out.max = scale(&rows.max);
    out
}

/// The columns where `|sample| × envelope` goes over 0 dBFS in any
/// channel, or with `channel`, in that one only (none past the last).
pub fn clip_columns(rows: &OverviewRows, envelope: &[f32], channel: Option<usize>) -> Vec<usize> {
    let n = rows.columns as usize;
    let ch = usize::from(rows.channels);
    let need = n.saturating_mul(ch);
    if n == 0 || ch == 0 || envelope.len() != n || rows.min.len() < need || rows.max.len() < need {
        return Vec::new();
    }
    let channels = match channel {
        Some(c) if c < ch => c..c + 1,
        Some(_) => 0..0,
        None => 0..ch,
    };
    (0..n)
        .filter(|&c| {
            let e = envelope[c];
            e.is_finite()
                && channels.clone().any(|k| {
                    let lo = rows.min[k * n + c];
                    let hi = rows.max[k * n + c];
                    (lo.is_finite() && lo.abs() * e > 1.) || (hi.is_finite() && hi.abs() * e > 1.)
                })
        })
        .collect()
}

/// The envelope's line on `channel`'s band: one point per column, at
/// `envelope × amplitude` up from the centre, held within the band.
pub fn envelope_line(
    envelope: &[f32],
    amplitude: u32,
    channel: usize,
    channels: usize,
    wave: Rect,
) -> Vec<Point> {
    if envelope.is_empty()
        || channels < 1
        || channel >= channels
        || !(wave.width > 0. && wave.height > 0.)
    {
        return Vec::new();
    }
    let band = wave.height / channels as f32;
    let centre = wave.y + band * (channel as f32 + 0.5);
    let w = wave.width / envelope.len() as f32;
    let a = amplitude.max(1) as f32;
    envelope
        .iter()
        .enumerate()
        .map(|(c, e)| {
            let level = if e.is_finite() {
                (e * a).clamp(0., 1.)
            } else {
                0.
            };
            Point {
                x: wave.x + (c as f32 + 0.5) * w,
                y: centre - level * band / 2.,
            }
        })
        .collect()
}
