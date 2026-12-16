// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! A circular delay line with fractional reads. Its length is fixed when
//! it is made (in `prepare`); writing and reading never allocate.

/// A power-of-two circular buffer of samples.
#[derive(Debug, Clone, Default)]
pub struct DelayLine {
    buf: Vec<f32>,
    mask: usize,
    /// Where the newest sample is.
    newest: usize,
    max_delay: usize,
}

impl DelayLine {
    /// A cleared line that can read up to `max_delay` frames back.
    /// Allocates; call from `prepare`.
    pub fn new(max_delay: usize) -> Self {
        let max_delay = max_delay.min(1 << 26);
        let len = (max_delay + 4).next_power_of_two();
        Self {
            buf: vec![0.0; len],
            mask: len - 1,
            newest: 0,
            max_delay,
        }
    }

    /// The longest delay a read reaches, in frames.
    pub fn max_delay(&self) -> usize {
        self.max_delay
    }

    /// Zeroes every sample. Real-time.
    pub fn clear(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
    }

    /// Writes the next sample; it becomes delay 0.
    #[inline]
    pub fn write(&mut self, x: f32) {
        self.newest = (self.newest + 1) & self.mask;
        if let Some(s) = self.buf.get_mut(self.newest) {
            *s = x;
        }
    }

    /// The sample written `d` writes ago (0 is the newest).
    #[inline]
    fn tap(&self, d: usize) -> f32 {
        let i = self.newest.wrapping_sub(d) & self.mask;
        self.buf.get(i).copied().unwrap_or(0.0)
    }

    /// The delay clamped to 0 … `max_delay`, split into whole frames and a
    /// fraction.
    #[inline]
    fn split(&self, d: f64) -> (usize, f64) {
        let d = if d.is_finite() {
            d.clamp(0.0, self.max_delay as f64)
        } else {
            0.0
        };
        let i = d as usize;
        (i, d - i as f64)
    }

    /// A linear-interpolated read `d` frames back. A whole `d` reads the
    /// sample exactly.
    #[inline]
    pub fn read_frac_linear(&self, d: f64) -> f32 {
        let (i, f) = self.split(d);
        let a = self.tap(i);
        if f == 0.0 {
            return a;
        }
        let b = self.tap(i + 1);
        (f64::from(a) + (f64::from(b) - f64::from(a)) * f) as f32
    }

    /// A cubic (Hermite) interpolated read `d` frames back, for modulated
    /// delays. A whole `d` reads the sample exactly. Below one frame the
    /// newer neighbour is the newest sample itself.
    #[inline]
    pub fn read_frac_cubic(&self, d: f64) -> f32 {
        let (i, f) = self.split(d);
        let x0 = self.tap(i);
        if f == 0.0 {
            return x0;
        }
        let xm1 = f64::from(if i == 0 { x0 } else { self.tap(i - 1) });
        let x0 = f64::from(x0);
        let x1 = f64::from(self.tap(i + 1));
        let x2 = f64::from(self.tap(i + 2));
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        (((c3 * f + c2) * f + c1) * f + x0) as f32
    }
}
