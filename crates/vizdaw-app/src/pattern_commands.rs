//! The read `pattern.get` (step sequencer plan Task 7). The other pattern
//! commands are the translator table's ([`crate::translated_commands`]).

use core_control::ControlError;
use core_control::registry::ArgValue;

use crate::commands::{check_names, from_viz, number};
use crate::document::DocumentModel;

/// `pattern.get`, which changes nothing.
pub const GET: &str = "pattern.get";

/// `pattern.get`: the pattern of `region`, as JSON.
pub fn get(
    args: &[(String, ArgValue)],
    doc: &DocumentModel,
) -> Result<serde_json::Value, ControlError> {
    check_names(GET, args)?;
    // The registry leaves it open.
    let region = number(GET, args, "region")?;
    let region = region.ok_or_else(|| ControlError::params(GET, "give `region`"))?;
    let read = doc.session().pattern_read(region);
    let row = read.map_err(|e| from_viz(&e))?;
    Ok(vizdaw_ffi::pattern::pattern_read_json(&row))
}
