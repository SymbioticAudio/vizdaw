//! A linear parameter ramp that lands exactly on its target (spec §10
//! smoothing: gains, mix, width and balance glide over 20 ms).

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
