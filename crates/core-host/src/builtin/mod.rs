//! VizDAW's built-in effects as a plug-in format (plug-in suite spec §8):
//! [`BuiltinFormat`] makes a [`BuiltinInstance`] from a `core_dsp` unit,
//! whose processor applies automation sample-accurately, passes the key
//! only when a sidechain is routed, and reports its values and gain
//! reduction through a lock-free mirror.

mod instance;
pub mod looper;
mod processor;
mod state;

pub use instance::BuiltinInstance;

use crate::error::HostError;
use crate::info::{AudioPortInfo, ParamInfo, PluginInfo, PluginKind, PortRole, Tail};
use crate::instance::{LoadRequest, PluginFormat, PluginInstance, PrepareJob, Prepared};
use core_dsp::{ParamSpec, UnitDescriptor};
use core_model::automation::{ParamTaper, ParamUnit};
use core_model::mixer::{ParamId, PluginFormat as Format, PluginRef};

/// The vendor every built-in reference names.
pub const BUILTIN_VENDOR: &str = "VizDAW";

/// The rate [`builtin_info`] reports latency at, before any activation.
const INFO_RATE: f64 = 48_000.0;

/// The built-in format: never scanned, never on disk.
#[derive(Debug, Default, Clone, Copy)]
pub struct BuiltinFormat;

impl PluginFormat for BuiltinFormat {
    fn format(&self) -> Format {
        Format::Builtin
    }

    fn prepare(&self, _req: &LoadRequest) -> PrepareJob {
        Box::new(|| Ok(Prepared(Box::new(()))))
    }

    fn finish(
        &mut self,
        req: &LoadRequest,
        _prepared: Prepared,
    ) -> Result<Box<dyn PluginInstance>, HostError> {
        match BuiltinInstance::new(&req.plugin.id) {
            Some(i) => Ok(Box::new(i)),
            None => Err(HostError::LoadFailed(format!(
                "{} is not in this version of VizDAW",
                shown_name(&req.plugin)
            ))),
        }
    }
}

/// The name a placeholder shows: the reference's, else its id.
fn shown_name(p: &PluginRef) -> &str {
    if p.name.trim().is_empty() {
        &p.id
    } else {
        &p.name
    }
}

/// Every built-in effect that can be picked, in name order: `core_dsp`'s
/// units, and the looper once it is offered.
pub fn units() -> Vec<&'static UnitDescriptor> {
    let mut all = core_dsp::registry().to_vec();
    all.extend(looper::LOOPER_OFFERED.then_some(&looper::LOOPER));
    all.sort_by_key(|d| d.name);
    all
}

/// The reference a slot holding unit `id` saves: format `Builtin`, the
/// unit's name, vendor "VizDAW" and its state version.
pub fn builtin_ref(id: &str) -> Option<PluginRef> {
    unit(id).map(reference)
}

/// The one of [`units`] with this id.
fn unit(id: &str) -> Option<&'static UnitDescriptor> {
    units().into_iter().find(|d| d.id == id)
}

pub(crate) fn reference(d: &UnitDescriptor) -> PluginRef {
    PluginRef {
        format: Format::Builtin,
        id: d.id.to_owned(),
        name: d.name.to_owned(),
        vendor: BUILTIN_VENDOR.to_owned(),
        version: d.state_version.to_string(),
    }
}

/// What unit `id` is, before activation: an effect with a stereo main
/// input and output (and a stereo sidechain input when it takes a key),
/// its parameters, and its latency and tail at the defaults (48 kHz).
pub fn builtin_info(id: &str) -> Option<PluginInfo> {
    let d = core_dsp::descriptor(id)?;
    let mut fx = core_dsp::make(id)?;
    let defaults: Vec<f64> = d.params.iter().map(|p| p.default).collect();
    fx.prepare(INFO_RATE, 512);
    fx.reset();
    Some(info_of(d, fx.latency(), tail(d, &defaults, INFO_RATE)))
}

/// The info of unit `d` with `latency` and `tail`.
pub(crate) fn info_of(d: &UnitDescriptor, latency: u32, tail: Tail) -> PluginInfo {
    let stereo = |name: &str, role| AudioPortInfo {
        name: name.to_owned(),
        channels: 2,
        role,
    };
    let mut inputs = vec![stereo("Main", PortRole::Main)];
    if d.key_input {
        inputs.push(stereo("Sidechain", PortRole::Sidechain));
    }
    PluginInfo {
        plugin: reference(d),
        kind: PluginKind::Effect,
        inputs,
        outputs: vec![stereo("Main", PortRole::Main)],
        note_input: false,
        params: d.params.iter().map(param_info).collect(),
        latency,
        tail,
    }
}

/// A unit's parameter as the host lists it.
pub(crate) fn param_info(p: &ParamSpec) -> ParamInfo {
    ParamInfo {
        id: ParamId(u64::from(p.id)),
        name: p.name.to_owned(),
        module: p.module.to_owned(),
        min: p.min,
        max: p.max,
        default: p.default,
        stepped: !p.choices.is_empty(),
        automatable: p.automatable,
        hidden: false,
        read_only: p.read_only,
        taper: match p.taper {
            core_dsp::Taper::Linear => ParamTaper::Linear,
            core_dsp::Taper::Log => ParamTaper::Log,
        },
        unit: match p.unit {
            core_dsp::Unit::None => ParamUnit::None,
            core_dsp::Unit::Db => ParamUnit::Db,
            core_dsp::Unit::Hz => ParamUnit::Hz,
            core_dsp::Unit::Ms => ParamUnit::Ms,
            core_dsp::Unit::Seconds => ParamUnit::Seconds,
            core_dsp::Unit::Percent => ParamUnit::Percent,
            core_dsp::Unit::Ratio => ParamUnit::Ratio,
        },
        choices: p.choices.iter().map(|c| (*c).to_owned()).collect(),
    }
}

/// The tail of unit `d` at `values` (by parameter index): the Reverb's
/// `1.6·decay + pre-delay` (spec §11.2); none for the others.
pub(crate) fn tail(d: &UnitDescriptor, values: &[f64], sample_rate: f64) -> Tail {
    if d.id != "reverb" {
        return Tail::None;
    }
    let value = |name: &str| {
        d.params
            .iter()
            .position(|p| p.name == name)
            .and_then(|i| values.get(i).copied())
            .unwrap_or(0.0)
    };
    let seconds = 1.6 * value("Decay") + value("Pre-Delay") / 1000.0;
    // Float-to-int `as` saturates (and maps NaN to 0).
    Tail::Frames((sample_rate * seconds).round().max(0.0) as u32)
}

/// Preset `name` of unit `d`: matched ignoring ASCII case, with `-`
/// accepted for `−` (U+2212), so "master -1 dbtp" finds "Master −1 dBTP".
pub(crate) fn find_preset(d: &UnitDescriptor, name: &str) -> Option<usize> {
    let fold = |s: &str| s.replace('\u{2212}', "-").to_ascii_lowercase();
    let want = fold(name.trim());
    d.presets.iter().position(|p| fold(p.name) == want)
}

/// Every non-read-only value of unit `id` under preset `preset` (matched
/// as [`find_preset`] does), in id order, defaults filled in.
pub fn preset_values(id: &str, preset: &str) -> Option<Vec<(ParamId, f64)>> {
    let d = core_dsp::descriptor(id)?;
    let p = d.presets.get(find_preset(d, preset)?)?;
    Some(
        core_dsp::preset_values(d, p)
            .into_iter()
            .map(|(id, v)| (ParamId(u64::from(id)), v))
            .collect(),
    )
}

/// The names of unit `id`'s factory presets, in order (none for an
/// unknown unit).
pub fn preset_names(id: &str) -> Vec<String> {
    core_dsp::descriptor(id).map_or_else(Vec::new, |d| {
        d.presets.iter().map(|p| p.name.to_owned()).collect()
    })
}

/// The category word Co-Producer reads for built-in unit `id`
/// (plugin-suite Task 7): `eq`, `dynamics`, `reverb`, `delay`,
/// `modulation`, `distortion` or `utility`; `None` for an unknown unit.
pub fn category_word(id: &str) -> Option<&'static str> {
    use core_dsp::Category;
    Some(match unit(id)?.category {
        Category::Eq => "eq",
        Category::Dynamics => "dynamics",
        Category::Reverb => "reverb",
        Category::Delay => "delay",
        Category::Modulation => "modulation",
        Category::Distortion => "distortion",
        Category::Utility => "utility",
    })
}
