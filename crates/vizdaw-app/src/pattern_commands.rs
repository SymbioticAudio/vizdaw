//! The pattern commands that are not the translator table's (step sequencer
//! plan Task 7): the read `pattern.get` and the add `pattern.create`. The
//! edits run through [`crate::translated_commands`].

use core_control::ControlError;
use core_control::registry::ArgValue;

use crate::commands::{Ran, check_names, from_viz, number, ran, wait_refusal};
use crate::document::DocumentModel;

/// `pattern.get`, which changes nothing.
pub const GET: &str = "pattern.get";
/// `pattern.create`, which takes named targets, so no key runs it.
pub const CREATE: &str = "pattern.create";

/// The whole number `name`, which the registry leaves open.
fn need(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<u64, ControlError> {
    number(id, args, name)?.ok_or_else(|| ControlError::params(id, format!("give `{name}`")))
}

/// `pattern.get`: the pattern of `region`, as JSON.
pub fn get(
    args: &[(String, ArgValue)],
    doc: &DocumentModel,
) -> Result<serde_json::Value, ControlError> {
    check_names(GET, args)?;
    let region = need(GET, args, "region")?;
    let read = doc.session().pattern_read(region);
    let row = read.map_err(|e| from_viz(&e))?;
    Ok(vizdaw_ffi::pattern::pattern_read_json(&row))
}

/// `pattern.create`; an open drag or a recording refuses first.
pub fn run_create(
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(CREATE, args)?;
    let track = need(CREATE, args, "track")?;
    let tick = need(CREATE, args, "tick")?;
    let length = need(CREATE, args, "length")?;
    let name = args.iter().find_map(|(n, v)| match v {
        ArgValue::Text(t) if n == "name" => Some(t.clone()),
        _ => None,
    });
    if let Some(e) = wait_refusal(doc) {
        return Err(e);
    }
    let result = doc.session().create_pattern(track, tick, length, name);
    doc.apply_result(result).map_err(|e| from_viz(&e))?;
    Ok(ran(doc))
}
