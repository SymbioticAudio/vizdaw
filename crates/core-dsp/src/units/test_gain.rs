//! `test-gain`: a unit for host tests only (feature `test-units`). It
//! passes the key when one is routed, else the input times its Gain,
//! which ramps over 20 ms. Freq and Mode do nothing audible; Latency
//! reports 0 or 64 frames.

use crate::dsp::{Ramp, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

const GAIN: usize = 0;
const LATENCY: usize = 3;

static PARAMS: [ParamSpec; 5] = [
    ParamSpec {
        id: 1,
        name: "Gain",
        module: "Gain",
        min: -60.0,
        max: 24.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::Db,
        choices: &[],
        automatable: true,
        read_only: false,
        affects_latency: false,
    },
    ParamSpec {
        id: 2,
        name: "Freq",
        module: "Gain",
        min: 20.0,
        max: 20_000.0,
        default: 1000.0,
        taper: Taper::Log,
        unit: Unit::Hz,
        choices: &[],
        automatable: true,
        read_only: false,
        affects_latency: false,
    },
    ParamSpec {
        id: 3,
        name: "Mode",
        module: "Gain",
        min: 0.0,
        max: 2.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices: &["A", "B", "C"],
        automatable: true,
        read_only: false,
        affects_latency: false,
    },
    ParamSpec {
        id: 4,
        name: "Latency",
        module: "Gain",
        min: 0.0,
        max: 1.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices: &["0", "64"],
        automatable: false,
        read_only: false,
        affects_latency: true,
    },
    ParamSpec {
        id: 5,
        name: "Gain Reduction",
        module: "Gain",
        min: -40.0,
        max: 0.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::Db,
        choices: &[],
        automatable: false,
        read_only: true,
        affects_latency: false,
    },
];

static PRESETS: [Preset; 2] = [
    Preset {
        name: "Unity",
        values: &[],
    },
    Preset {
        name: "Minus Six",
        values: &[(1, -6.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "test-gain",
    name: "Test Gain",
    category: Category::Utility,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: true,
    state_version: 1,
    // Gain at its +24 dB maximum (a routed key passes at unity).
    max_gain_db: 24.0,
};

fn db_to_gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The `test-gain` effect.
pub(crate) struct TestGain {
    values: [f64; 5],
    gain: Ramp,
    /// Frames in a 20 ms ramp at the current rate.
    ramp_frames: u32,
}

impl TestGain {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 5];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        Self {
            values,
            gain: Ramp::new(1.0),
            ramp_frames: 960,
        }
    }
}

impl Effect for TestGain {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        };
        self.ramp_frames = (0.02 * sr).round().clamp(1.0, f64::from(u32::MAX)) as u32;
    }

    fn reset(&mut self) {
        self.gain.settle();
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let (Some(spec), Some(v)) = (PARAMS.get(index), self.values.get_mut(index)) else {
            return;
        };
        if spec.read_only {
            return;
        }
        *v = sanitize_param(spec, plain);
        if index == GAIN {
            self.gain.set_target(db_to_gain(*v), self.ramp_frames);
        }
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        _transport: &Transport,
    ) {
        match key {
            Some((kl, kr)) => {
                let mut kl = kl.iter();
                let mut kr = kr.iter();
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    self.gain.next();
                    *l = sanitize_sample(kl.next().copied().unwrap_or(0.0));
                    *r = sanitize_sample(kr.next().copied().unwrap_or(0.0));
                }
            }
            None => {
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let g = self.gain.next();
                    *l = sanitize_sample(sanitize_sample(*l) * g);
                    *r = sanitize_sample(sanitize_sample(*r) * g);
                }
            }
        }
    }

    fn latency(&self) -> u32 {
        if self.values.get(LATENCY).copied().unwrap_or(0.0) >= 0.5 {
            64
        } else {
            0
        }
    }

    fn gain_reduction_db(&self) -> f32 {
        let g = f64::from(self.gain.value());
        if g > 0.0 {
            (20.0 * g.log10()).clamp(-40.0, 0.0) as f32
        } else {
            -40.0
        }
    }
}
