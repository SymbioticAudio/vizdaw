//! Parameter tables, presets and unit descriptions (plug-in suite spec
//! §8, §10).

/// How a parameter's range maps to a 0–1 control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Taper {
    /// Evenly over the range.
    Linear,
    /// Evenly over the range's ratio: `min·(max/min)^n`.
    Log,
}

/// The display unit of a parameter's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A plain number.
    None,
    /// Decibels.
    Db,
    /// Hertz.
    Hz,
    /// Milliseconds.
    Ms,
    /// Seconds.
    Seconds,
    /// Percent.
    Percent,
    /// A ratio, shown as `n:1`.
    Ratio,
}

/// The kind of effect a unit is, for menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    /// Equalisers and filters.
    Eq,
    /// Compressors, limiters and gates.
    Dynamics,
    /// Reverbs.
    Reverb,
    /// Delays.
    Delay,
    /// Chorus, flanger and phaser.
    Modulation,
    /// Saturation and distortion.
    Distortion,
    /// Gain, pan and other tools.
    Utility,
}

/// One parameter of a unit. Ids start at 1 and are append-only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamSpec {
    /// The id saved in songs and automation; never renumbered.
    pub id: u32,
    /// The name shown in the parameter window.
    pub name: &'static str,
    /// The group the parameter belongs to.
    pub module: &'static str,
    /// The lowest plain value.
    pub min: f64,
    /// The highest plain value.
    pub max: f64,
    /// The plain value of a new instance.
    pub default: f64,
    /// How the range maps to a 0–1 control.
    pub taper: Taper,
    /// The display unit.
    pub unit: Unit,
    /// The texts of a stepped parameter, for values `0..len`. Empty for a
    /// continuous one.
    pub choices: &'static [&'static str],
    /// Whether automation may move it.
    pub automatable: bool,
    /// Whether the unit reports it rather than takes it (gain reduction).
    pub read_only: bool,
    /// Whether changing it changes the unit's latency (and restarts it).
    pub affects_latency: bool,
}

/// A factory preset. A parameter it does not list takes its default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    /// The preset's name.
    pub name: &'static str,
    /// `(parameter id, plain value)` pairs.
    pub values: &'static [(u32, f64)],
}

/// The static description of a unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitDescriptor {
    /// The id saved in songs (`PluginRef.id` of format `builtin`).
    pub id: &'static str,
    /// The name shown in menus.
    pub name: &'static str,
    /// The kind of effect.
    pub category: Category,
    /// The parameters, in id order.
    pub params: &'static [ParamSpec],
    /// The factory presets.
    pub presets: &'static [Preset],
    /// Whether the unit takes a sidechain key.
    pub key_input: bool,
    /// The version of the unit's saved state.
    pub state_version: u32,
    /// The largest static gain, in dB, the unit can apply at any parameter
    /// setting: every gain-like parameter at its maximum, with boosts that
    /// can stack (an EQ's bands at one frequency) added up. 0 for a unit
    /// that never boosts. The conformance fuzz allows output up to the
    /// input's peak + this + 6 dB; more is a blow-up.
    pub max_gain_db: f32,
}

/// `v` made safe for `spec`: NaN takes the default, infinities and values
/// out of range clamp, and a choice rounds to a step.
pub fn sanitize_param(spec: &ParamSpec, v: f64) -> f64 {
    if v.is_nan() {
        return spec.default;
    }
    let v = v.clamp(spec.min, spec.max);
    if spec.choices.is_empty() {
        v
    } else {
        v.round().clamp(spec.min, spec.max)
    }
}

/// Every non-read-only parameter's value under `preset`, in id order; a
/// parameter the preset does not list takes its default. Control thread.
pub fn preset_values(unit: &UnitDescriptor, preset: &Preset) -> Vec<(u32, f64)> {
    unit.params
        .iter()
        .filter(|p| !p.read_only)
        .map(|p| {
            let v = preset
                .values
                .iter()
                .find(|(id, _)| *id == p.id)
                .map_or(p.default, |&(_, v)| sanitize_param(p, v));
            (p.id, v)
        })
        .collect()
}
