//! A built-in's saved state (spec §7): UTF-8 JSON
//! `{"unit":…, "version":1, "params":[[id, v], …]}` with every
//! non-read-only parameter in id order.

use crate::error::HostError;
use core_dsp::{UnitDescriptor, sanitize_param};
use serde_json::{Value, json};

/// The state of unit `d` at `values` (by parameter index).
pub(crate) fn encode(d: &UnitDescriptor, values: &[f64]) -> Vec<u8> {
    let params: Vec<Value> = d
        .params
        .iter()
        .zip(values)
        .filter(|(p, _)| !p.read_only)
        .map(|(p, v)| json!([p.id, v]))
        .collect();
    json!({ "unit": d.id, "version": d.state_version, "params": params })
        .to_string()
        .into_bytes()
}

/// The values (by parameter index) `data` gives unit `d`: an id it does
/// not know is ignored, a missing one takes its default, NaN (or any
/// non-number) its default, and values out of range clamp. A state of
/// another unit, of a newer state version, or not a state at all, is
/// refused.
pub(crate) fn decode(d: &UnitDescriptor, data: &[u8]) -> Result<Vec<f64>, HostError> {
    let v: Value = serde_json::from_slice(data)
        .map_err(|e| HostError::StateRejected(format!("not a built-in effect's state: {e}")))?;
    let unit = v.get("unit").and_then(Value::as_str);
    if unit != Some(d.id) {
        return Err(HostError::StateRejected(format!(
            "the state is of {}, not of {}",
            unit.unwrap_or("an unknown unit"),
            d.id
        )));
    }
    // A later build's state is refused, not read down: reading it would
    // drop what this build does not know, and the next save would write
    // the reduced state over it. No version is version 1.
    let version = v.get("version").map_or(Some(1), Value::as_u64);
    match version {
        Some(n) if n <= u64::from(d.state_version) => {}
        _ => {
            return Err(HostError::StateRejected(format!(
                "the state of {} has version {}, newer than (or unknown to) \
                 this build, which reads up to version {}",
                d.id,
                v.get("version").map_or_else(String::new, Value::to_string),
                d.state_version
            )));
        }
    }
    let mut values: Vec<f64> = d.params.iter().map(|p| p.default).collect();
    let pairs = v.get("params").and_then(Value::as_array);
    for pair in pairs.into_iter().flatten() {
        let Some(id) = pair.get(0).and_then(Value::as_u64) else {
            continue;
        };
        let Some(i) = d.params.iter().position(|p| u64::from(p.id) == id) else {
            continue;
        };
        let (Some(spec), Some(slot)) = (d.params.get(i), values.get_mut(i)) else {
            continue;
        };
        if spec.read_only {
            continue;
        }
        let raw = pair.get(1).and_then(Value::as_f64).unwrap_or(f64::NAN);
        *slot = sanitize_param(spec, raw);
    }
    Ok(values)
}
