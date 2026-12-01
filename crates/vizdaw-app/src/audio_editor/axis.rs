//! The Audio Editor's time axis (plan 7c Ruling 3, `M/FrameAxis.swift`):
//! media frames to points. `x` is relative to the waveform rect's left
//! edge. The operations clamp; a struct literal stores what it is given.

/// Media frames per point, and the frame at `x = 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameAxis {
    pub frames_per_point: f64,
    pub origin_frame: f64,
}

impl Default for FrameAxis {
    /// 512 frames per point at the file's start (`M/FrameAxis.swift:14`).
    fn default() -> Self {
        FrameAxis {
            frames_per_point: 512.,
            origin_frame: 0.,
        }
    }
}

/// A width as Swift's `max(width, 1)`; a non-finite width counts as 1.
fn width_of(width: f32) -> f64 {
    if width.is_finite() {
        f64::from(width).max(1.)
    } else {
        1.
    }
}

impl FrameAxis {
    /// The closest zoom: one frame per point (`M/FrameAxis.swift:12`).
    pub const MIN_FRAMES_PER_POINT: f64 = 1.;

    pub fn x(&self, frame: f64) -> f32 {
        ((frame - self.origin_frame) / self.frames_per_point) as f32
    }

    pub fn frame_at(&self, x: f32) -> f64 {
        self.origin_frame + f64::from(x) * self.frames_per_point
    }

    /// The farthest zoom: the whole file in half the width.
    pub fn max_frames_per_point(media_frames: u64, width: f32) -> f64 {
        (2. * media_frames.max(1) as f64 / width_of(width)).max(1.)
    }

    /// The region plus 5% of its length each side (`M/FrameAxis.swift:29-37`).
    pub fn fit(offset: u64, length: u64, width: f32, media_frames: u64) -> FrameAxis {
        let margin = (length / 20).max(1) as f64;
        let visible = length as f64 + 2. * margin;
        let fpp = (visible / width_of(width))
            .max(Self::MIN_FRAMES_PER_POINT)
            .min(Self::max_frames_per_point(media_frames, width));
        FrameAxis {
            frames_per_point: fpp,
            origin_frame: offset as f64 - margin,
        }
        .clamped(width, media_frames)
    }

    /// `frames_per_point / factor` (above 1 zooms in) keeping the frame
    /// under `around_x`; a factor that is not finite or ≤ 0 gives `self`.
    pub fn zoomed(&self, factor: f64, around_x: f32, width: f32, media_frames: u64) -> FrameAxis {
        if !(factor.is_finite() && factor > 0.) {
            return *self;
        }
        let x = if around_x.is_finite() { around_x } else { 0. };
        let fpp = (self.frames_per_point / factor)
            .max(Self::MIN_FRAMES_PER_POINT)
            .min(Self::max_frames_per_point(media_frames, width));
        let under = self.frame_at(x);
        FrameAxis {
            frames_per_point: fpp,
            origin_frame: under - f64::from(x) * fpp,
        }
        .clamped(width, media_frames)
    }

    /// Moves the view `dx` points right, the origin held within
    /// `−w·fpp/2 … media_frames − w·fpp/2`.
    pub fn scrolled(&self, dx: f32, width: f32, media_frames: u64) -> FrameAxis {
        let by = if dx.is_finite() {
            f64::from(dx) * self.frames_per_point
        } else {
            0.
        };
        FrameAxis {
            frames_per_point: self.frames_per_point,
            origin_frame: self.origin_frame + by,
        }
        .clamped(width, media_frames)
    }

    /// A non-finite axis is repaired here to 512 / 0, never kept.
    fn clamped(&self, width: f32, media_frames: u64) -> FrameAxis {
        let mut out = *self;
        if !(out.frames_per_point.is_finite() && out.frames_per_point > 0.) {
            out.frames_per_point = 512.;
        }
        if !out.origin_frame.is_finite() {
            out.origin_frame = 0.;
        }
        let half = width_of(width) * out.frames_per_point / 2.;
        // `max` then `min`, not `clamp`: the bounds may not be finite.
        let held = out.origin_frame.max(-half).min(media_frames as f64 - half);
        if held.is_finite() {
            out.origin_frame = held;
        }
        out
    }
}
