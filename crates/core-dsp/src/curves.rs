//! What a built-in's settings do, as curves to draw (plug-in panels
//! design, 2026-12-21). Each calls the unit's own coefficient, gain or
//! shaper function, so a drawn curve cannot drift from the sound. Not
//! real-time code: the panels call it when they draw.
//!
//! Settings come as `value`, a function from a parameter's ID to its plain
//! value.

use crate::dsp::Coeffs;
use crate::units::{channel_eq, compressor, gate, reverb, saturator};

/// The bands of the Channel EQ, low shelf to high shelf.
pub const EQ_BANDS: usize = 5;

/// The Channel EQ's response at some settings.
#[derive(Debug, Clone)]
pub struct EqResponse {
    bands: [Coeffs; EQ_BANDS],
    /// The high- and low-pass, two sections each (identity when off).
    passes: [Coeffs; 4],
    gain_db: f64,
    sample_rate: f64,
}

impl EqResponse {
    /// The response at `value`'s settings and `sample_rate`.
    pub fn new(value: impl Fn(u32) -> f64, sample_rate: f64) -> Self {
        let (bands, passes, gain_db) = channel_eq::response(&value, sample_rate);
        Self {
            bands,
            passes,
            gain_db,
            sample_rate,
        }
    }

    /// Everything together at `freq` Hz, in dB (the gains included).
    pub fn db(&self, freq: f64) -> f64 {
        let all = self.bands.iter().chain(&self.passes);
        self.gain_db
            + all
                .map(|c| c.magnitude_db(freq, self.sample_rate))
                .sum::<f64>()
    }

    /// Band `i` (0–4) alone at `freq` Hz, in dB; 0 for another index.
    pub fn band_db(&self, i: usize, freq: f64) -> f64 {
        self.bands
            .get(i)
            .map_or(0.0, |c| c.magnitude_db(freq, self.sample_rate))
    }
}

/// The Compressor's settled output for a steady `input_db`, makeup
/// included (Mix at 100 %).
pub fn compressor_out(value: impl Fn(u32) -> f64, input_db: f64) -> f64 {
    let (threshold, ratio, knee) = (value(1), value(2).max(1.0), value(3));
    let auto = value(7) >= 0.5;
    input_db
        + compressor::reduction_db(input_db - threshold, 1.0 / ratio - 1.0, knee)
        + compressor::makeup_db(value(6), auto, threshold, ratio)
}

/// The Limiter's settled output for a steady `input_db`.
pub fn limiter_out(value: impl Fn(u32) -> f64, input_db: f64) -> f64 {
    (input_db + value(1)).min(value(2))
}

/// The Gate's settled output for a steady `input_db`, the gate closed
/// below its threshold.
pub fn gate_out(value: impl Fn(u32) -> f64, input_db: f64) -> f64 {
    let over = input_db - value(1);
    if over >= 0.0 {
        return input_db;
    }
    input_db + gate::closed_db(over, value(3) - 1.0, value(4))
}

/// The Saturator's wet output for input `x` (Drive, Curve and Asymmetry).
pub fn saturator_out(value: impl Fn(u32) -> f64, x: f64) -> f64 {
    saturator::shape(value(2), value(1), value(3), x)
}

/// The seconds the Reverb's tail takes to fall 60 dB at `freq` Hz.
pub fn reverb_decay(value: impl Fn(u32) -> f64, freq: f64, sample_rate: f64) -> f64 {
    reverb::decay_at(value(1), value(4), value(5), value(6), freq, sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UnitDescriptor;
    use std::collections::HashMap;

    fn find(id: &str) -> Option<&'static UnitDescriptor> {
        crate::descriptor(id)
    }

    /// `unit`'s defaults with `set` over them, by ID.
    fn at(id: &str, set: &[(u32, f64)]) -> impl Fn(u32) -> f64 + use<> {
        let unit: &UnitDescriptor = find(id).unwrap();
        let mut all: HashMap<u32, f64> = unit.params.iter().map(|p| (p.id, p.default)).collect();
        all.extend(set.iter().copied());
        move |i| all[&i]
    }

    /// Half the peak-to-peak settled output level of a sine of `level` dB at `hz` through
    /// unit `id`.
    fn measured(id: &str, set: &[(u32, f64)], hz: f64, level: f64) -> f64 {
        let sr = 48_000.0;
        let unit = find(id).unwrap();
        let mut fx = crate::make(id).unwrap();
        fx.prepare(sr, 512);
        for (pid, v) in set {
            let i = unit.params.iter().position(|p| p.id == *pid).unwrap();
            fx.set_param(i, *v);
        }
        fx.reset();
        let amp = 10f64.powf(level / 20.0);
        let (mut most, mut least) = (0f64, 0f64);
        for block in 0..400usize {
            let mut l: Vec<f32> = (0..512)
                .map(|i| {
                    let t = (block * 512 + i) as f64 / sr;
                    (amp * (std::f64::consts::TAU * hz * t).sin()) as f32
                })
                .collect();
            let mut r = l.clone();
            fx.process(&mut l, &mut r, None, &crate::Transport::default());
            if block > 350 {
                most = l.iter().fold(most, |p, x| p.max(f64::from(*x)));
                least = l.iter().fold(least, |p, x| p.min(f64::from(*x)));
            }
        }
        20.0 * ((most - least) / 2.0).max(1e-9).log10()
    }

    #[test]
    fn the_eq_curve_is_what_the_eq_does() {
        let set = [
            (1, 2.0),
            (2, 1.0),
            (3, 100.0),
            (4, 3.0),
            (8, 400.0),
            (9, -6.0),
            (14, 3000.0),
            (15, 5.0),
            (17, 9000.0),
            (18, 3.0),
            (20, 1.0),
            (22, 0.0),
        ];
        let eq = EqResponse::new(at("channel-eq", &set), 48_000.0);
        for hz in [60.0, 100.0, 400.0, 1000.0, 3000.0, 9000.0] {
            let heard = measured("channel-eq", &set, hz, -20.0) + 20.0;
            assert!(
                (eq.db(hz) - heard).abs() < 0.2,
                "{hz}: {} {heard}",
                eq.db(hz)
            );
        }
        assert!((eq.band_db(3, 3000.0) - 5.0).abs() < 1e-6);
        assert_eq!(eq.band_db(9, 100.0), 0.0);
        let flat = EqResponse::new(at("channel-eq", &[]), 48_000.0);
        assert!(flat.db(1000.0).abs() < 1e-9);
    }

    #[test]
    fn the_dynamics_curves_are_what_they_do() {
        let c = [
            (1, -30.0),
            (2, 4.0),
            (3, 6.0),
            (6, 3.0),
            (7, 1.0),
            (4, 0.01),
            (5, 3000.0),
        ];
        let g = [(1, -30.0), (3, 2.0), (4, 40.0)];
        let l = [(1, 6.0), (2, -3.0), (4, 0.0)];
        for level in [-45.0, -31.0, -20.0, -6.0] {
            for (id, set, drawn) in [
                (
                    "compressor",
                    &c[..],
                    compressor_out(at("compressor", &c), level),
                ),
                ("gate", &g[..], gate_out(at("gate", &g), level)),
                ("limiter", &l[..], limiter_out(at("limiter", &l), level)),
            ] {
                let heard = measured(id, set, 1000.0, level);
                assert!((drawn - heard).abs() < 0.6, "{id} {level}: {drawn} {heard}");
            }
        }
    }

    #[test]
    fn the_saturator_curve_is_what_it_does() {
        for curve in 0..4 {
            let set = [(1, 12.0), (2, f64::from(curve)), (4, 20_000.0), (7, 0.0)];
            let out = |x| saturator_out(at("saturator", &set), x);
            let drawn = (out(0.5) - out(-0.5)) / 2.0;
            let heard = 10f64.powf(measured("saturator", &set, 1000.0, -6.0206) / 20.0);
            assert!((drawn - heard).abs() < 0.03, "{curve}: {drawn} {heard}");
        }
        assert_eq!(saturator_out(at("saturator", &[(3, 80.0)]), 0.0), 0.0);
    }

    #[test]
    fn the_high_end_decays_sooner() {
        let v = at("reverb", &[(4, 2.0), (6, 4000.0)]);
        let low = reverb_decay(&v, 50.0, 48_000.0);
        assert!((low - 2.0).abs() < 0.05, "{low}");
        let high = reverb_decay(&v, 8000.0, 48_000.0);
        assert!(high > 0.0 && high < 0.5 * low, "{high}");
    }
}
