//! Reading a translator's registry arguments (gap slice spec §5.2). Every
//! argument is hostile: each is read by name and checked again here, and a
//! missing, wrong or out-of-range value is `VizError::Model` with words
//! naming the parameter. Translators read their arguments only through
//! these.

use crate::error::VizError;
use core_control::registry::{self, ArgValue};
use core_model::document::Document;
use core_model::ids::{LaneId, SeqId};
use core_model::mixer::{GAIN_FLOOR_DB, GAIN_MAX_DB};

pub(crate) fn model(message: impl Into<String>) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

fn arg<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a ArgValue> {
    args.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// A whole number, if given.
pub(crate) fn opt_int(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<Option<i64>, VizError> {
    match arg(args, name) {
        None => Ok(None),
        Some(ArgValue::Int(i)) => Ok(Some(*i)),
        Some(_) => Err(model(format!("{id}: `{name}` must be a whole number"))),
    }
}

/// A required whole number.
pub(crate) fn need_int(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<i64, VizError> {
    opt_int(id, args, name)?.ok_or_else(|| model(format!("{id}: give `{name}`")))
}

/// An ID, if given: 0 or more, as a song's first sequence and track are 0.
pub(crate) fn opt_id(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<Option<u64>, VizError> {
    opt_int(id, args, name)?
        .map(|v| u64::try_from(v).map_err(|_| model(format!("{id}: `{name}` is out of range"))))
        .transpose()
}

/// A required ID, as [`opt_id`].
pub(crate) fn need_id(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<u64, VizError> {
    opt_id(id, args, name)?.ok_or_else(|| model(format!("{id}: give `{name}`")))
}

/// A text, if given.
pub(crate) fn opt_text<'a>(
    id: &str,
    args: &'a [(String, ArgValue)],
    name: &str,
) -> Result<Option<&'a str>, VizError> {
    match arg(args, name) {
        None => Ok(None),
        Some(ArgValue::Text(t)) => Ok(Some(t)),
        Some(_) => Err(model(format!("{id}: `{name}` must be text"))),
    }
}

/// A required text.
pub(crate) fn need_text<'a>(
    id: &str,
    args: &'a [(String, ArgValue)],
    name: &str,
) -> Result<&'a str, VizError> {
    opt_text(id, args, name)?.ok_or_else(|| model(format!("{id}: give `{name}` as text")))
}

/// A true or false, if given.
pub(crate) fn opt_flag(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<Option<bool>, VizError> {
    match arg(args, name) {
        None => Ok(None),
        Some(ArgValue::Flag(b)) => Ok(Some(*b)),
        Some(_) => Err(model(format!("{id}: `{name}` must be true or false"))),
    }
}

/// A required true or false.
pub(crate) fn need_flag(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<bool, VizError> {
    opt_flag(id, args, name)?.ok_or_else(|| model(format!("{id}: give `{name}`")))
}

/// A level in dB as text, if given: a plain decimal from −144 to 12, or
/// `-inf`, which is the floor (silence).
pub(crate) fn opt_db(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<Option<f64>, VizError> {
    opt_text(id, args, name)?
        .map(|t| {
            if t == "-inf" {
                return Ok(GAIN_FLOOR_DB);
            }
            registry::decimal(t, GAIN_FLOOR_DB, GAIN_MAX_DB)
                .map_err(|m| model(format!("{id}: `{name}` {m}, or \"-inf\"")))
        })
        .transpose()
}

/// The track `seq`, `lane` name, checked against `doc`: an unknown
/// sequence names `seq`, a lane not in it names `lane`.
pub(crate) fn track(
    id: &str,
    doc: &Document,
    args: &[(String, ArgValue)],
) -> Result<(SeqId, LaneId), VizError> {
    let seq = SeqId(need_id(id, args, "seq")?);
    let lane = LaneId(need_id(id, args, "lane")?);
    let s = doc
        .sequence(seq)
        .map_err(|_| model(format!("{id}: `seq` names no sequence")))?;
    if !s.lanes.iter().any(|l| l.id == lane) {
        return Err(model(format!(
            "{id}: `lane` names no track of that sequence"
        )));
    }
    Ok((seq, lane))
}

/// A required list of IDs ("1,2,3"), by the gate's own rule
/// ([`core_control::co_producer::id_list`]).
pub(crate) fn id_list(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<Vec<u64>, VizError> {
    core_control::co_producer::id_list(need_text(id, args, name)?)
        .map_err(|m| model(format!("{id}: `{name}`: {m}")))
}

/// A keyboard slot's modifiers as text ("cmd+opt"), if given, by the
/// slot's own rule ([`core_control::bindings::slot_modifiers`]): its
/// bits; 0 when not given.
pub(crate) fn opt_modifiers(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<u8, VizError> {
    opt_text(id, args, name)?
        .map_or(Ok(0), core_control::bindings::slot_modifiers)
        .map_err(|m| model(format!("{id}: `{name}`: {m}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> Vec<(String, ArgValue)> {
        vec![
            ("seq".into(), ArgValue::Int(0)),
            ("neg".into(), ArgValue::Int(-1)),
            ("name".into(), ArgValue::Text("Bass".into())),
            ("on".into(), ArgValue::Flag(true)),
            ("gain".into(), ArgValue::Text("-3".into())),
            ("floor".into(), ArgValue::Text("-inf".into())),
            ("loud".into(), ArgValue::Text("13".into())),
            ("ids".into(), ArgValue::Text("1, 2,3".into())),
            ("twice".into(), ArgValue::Text("1,1".into())),
        ]
    }

    fn message(e: VizError) -> String {
        match e {
            VizError::Model { message } => message,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn values_are_read_by_name_and_kind() {
        let a = args();
        assert_eq!(need_id("x", &a, "seq").unwrap(), 0);
        assert_eq!(opt_id("x", &a, "lane").unwrap(), None);
        assert_eq!(need_int("x", &a, "neg").unwrap(), -1);
        assert_eq!(opt_int("x", &a, "tick").unwrap(), None);
        assert_eq!(need_text("x", &a, "name").unwrap(), "Bass");
        assert_eq!(opt_text("x", &a, "colour").unwrap(), None);
        assert_eq!(opt_flag("x", &a, "on").unwrap(), Some(true));
        assert_eq!(opt_flag("x", &a, "off").unwrap(), None);
        assert_eq!(opt_db("x", &a, "gain").unwrap(), Some(-3.0));
        assert_eq!(opt_db("x", &a, "floor").unwrap(), Some(GAIN_FLOOR_DB));
        assert_eq!(opt_db("x", &a, "level").unwrap(), None);
        assert_eq!(id_list("x", &a, "ids").unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn hostile_values_are_model_errors_naming_the_parameter() {
        let a = args();
        let cases = [
            (message(need_id("x", &a, "neg").unwrap_err()), "`neg`"),
            (message(need_id("x", &a, "lane").unwrap_err()), "`lane`"),
            (message(need_id("x", &a, "name").unwrap_err()), "`name`"),
            (message(need_int("x", &a, "on").unwrap_err()), "`on`"),
            (message(need_text("x", &a, "seq").unwrap_err()), "`seq`"),
            (
                message(need_text("x", &a, "colour").unwrap_err()),
                "`colour`",
            ),
            (message(opt_flag("x", &a, "seq").unwrap_err()), "`seq`"),
            (message(opt_db("x", &a, "loud").unwrap_err()), "`loud`"),
            (message(opt_db("x", &a, "seq").unwrap_err()), "`seq`"),
            (message(id_list("x", &a, "twice").unwrap_err()), "`twice`"),
            (message(id_list("x", &a, "none").unwrap_err()), "`none`"),
        ];
        for (m, name) in cases {
            assert!(m.starts_with("x: ") && m.contains(name), "{m}");
        }
    }
}
