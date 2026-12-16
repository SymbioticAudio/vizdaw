//! Parameter ramps that land exactly on their target (spec §10
//! smoothing: gains, mix, width and balance glide linearly over 20 ms;
//! filter frequencies glide evenly in octaves).

/// A value gliding linearly to a target over a set number of frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    start: f64,
    target: f64,
    /// Frames the current glide takes.
    frames: u32,
    /// Frames of it already taken.
    done: u32,
    current: f32,
}

impl Ramp {
    /// A settled ramp at `v`.
    pub fn new(v: f32) -> Self {
        Self {
            start: f64::from(v),
            target: f64::from(v),
            frames: 0,
            done: 0,
            current: v,
        }
    }

    /// Glides from the current value to `v` over `frames` frames; the
    /// `frames`-th [`Ramp::next`] returns `v` exactly. Zero frames jumps.
    /// A target equal to the one already set changes nothing; a non-finite
    /// one is ignored.
    pub fn set_target(&mut self, v: f32, frames: u32) {
        if !v.is_finite() || f64::from(v) == self.target {
            return;
        }
        self.target = f64::from(v);
        if frames == 0 {
            self.jump(v);
            return;
        }
        self.start = f64::from(self.current);
        self.frames = frames;
        self.done = 0;
    }

    /// Jumps to `v` and settles there (non-finite values are ignored).
    pub fn jump(&mut self, v: f32) {
        if !v.is_finite() {
            return;
        }
        self.start = f64::from(v);
        self.target = f64::from(v);
        self.frames = 0;
        self.done = 0;
        self.current = v;
    }

    /// Lands on the target at once.
    pub fn settle(&mut self) {
        self.jump(self.target as f32);
    }

    /// Advances one frame and returns the value for it. (The plan names it
    /// `next`; a ramp never ends, so it is not an `Iterator`.)
    #[allow(clippy::should_implement_trait)]
    #[inline]
    pub fn next(&mut self) -> f32 {
        if self.done < self.frames {
            self.done += 1;
            self.current = if self.done == self.frames {
                self.frames = 0;
                self.done = 0;
                self.start = self.target;
                self.target as f32
            } else {
                (self.start
                    + (self.target - self.start) * f64::from(self.done) / f64::from(self.frames))
                    as f32
            };
        }
        self.current
    }

    /// The value of the last frame.
    pub fn value(&self) -> f32 {
        self.current
    }

    /// The value the ramp is heading for.
    pub fn target(&self) -> f32 {
        self.target as f32
    }

    /// Whether the ramp has landed.
    pub fn is_settled(&self) -> bool {
        self.frames == 0
    }
}

/// A positive value gliding to a target evenly in its logarithm (the same
/// ratio every frame), in `f64`: for filter frequencies, which a sweep
/// should cross at an even number of octaves per second. It lands exactly
/// on the target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogRamp {
    /// ln of the glide's start.
    start: f64,
    /// ln of the target.
    target_ln: f64,
    target: f64,
    frames: u32,
    done: u32,
    current: f64,
}

impl LogRamp {
    /// A settled ramp at `v` (a value that is not finite and positive
    /// gives 1).
    pub fn new(v: f64) -> Self {
        let v = if v.is_finite() && v > 0.0 { v } else { 1.0 };
        Self {
            start: v.ln(),
            target_ln: v.ln(),
            target: v,
            frames: 0,
            done: 0,
            current: v,
        }
    }

    /// Glides from the current value to `v` over `frames` frames; the
    /// `frames`-th [`LogRamp::next`] returns `v` exactly. Zero frames
    /// jumps. A target equal to the one set changes nothing; one that is
    /// not finite and positive is ignored.
    pub fn set_target(&mut self, v: f64, frames: u32) {
        if !(v.is_finite() && v > 0.0) || v == self.target {
            return;
        }
        self.target = v;
        self.target_ln = v.ln();
        if frames == 0 {
            self.settle();
            return;
        }
        self.start = self.current.ln();
        self.frames = frames;
        self.done = 0;
    }

    /// Lands on the target at once.
    pub fn settle(&mut self) {
        self.start = self.target_ln;
        self.frames = 0;
        self.done = 0;
        self.current = self.target;
    }

    /// Advances one frame and returns the value for it.
    #[allow(clippy::should_implement_trait)]
    #[inline]
    pub fn next(&mut self) -> f64 {
        if self.done < self.frames {
            self.done += 1;
            if self.done == self.frames {
                self.settle();
            } else {
                let t = f64::from(self.done) / f64::from(self.frames);
                self.current = (self.start + (self.target_ln - self.start) * t).exp();
            }
        }
        self.current
    }

    /// The value of the last frame.
    pub fn value(&self) -> f64 {
        self.current
    }

    /// Whether the ramp has landed.
    pub fn is_settled(&self) -> bool {
        self.frames == 0
    }
}
