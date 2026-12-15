//! The sequence edits of the gap slice (Task 10: H4, L7): a sequence's
//! name, comment and keyboard slot, and deleting it with every reference
//! to it. `sequence.new` and `sequence.duplicate` are adds, run by the
//! app, not here. Sequences carry no owner flag, so every item these make
//! asks (spec §12 C4). Each checks its sequence against the song, so a
//! hostile argument is a `Model` error naming it, never a panic.

use super::args::{model, need_id, need_text};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use core_control::registry::{self, ArgValue, KEY_SLOT_MAX};
use core_model::command::{Command, SequenceCmd};
use core_model::document::Document;
use core_model::ids::SeqId;
use core_model::sequence::KeySlot;

/// The refusal of deleting the song's only sequence.
pub const LAST_SEQUENCE: &str = "A song keeps at least one sequence.";

/// The sequence `seq` names, checked against `doc`.
fn seq_of(id: &str, doc: &Document, args: &[(String, ArgValue)]) -> Result<SeqId, VizError> {
    let seq = SeqId(need_id(id, args, "seq")?);
    doc.sequence(seq)
        .map_err(|_| model(format!("{id}: `seq` names no sequence")))?;
    Ok(seq)
}

/// `sequence.rename`: to a name the track rename rule takes (trimmed, not
/// empty, no control or zero-width characters).
pub(crate) fn rename(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let seq = seq_of(id, doc, args)?;
    let name = core_model::lane::valid_name(need_text(id, args, "name")?).ok_or_else(|| {
        model(format!(
            "{id}: `name` cannot be empty or hold control or zero-width characters"
        ))
    })?;
    Ok(vec![Command::Sequence(SequenceCmd::Rename {
        seq,
        name: name.to_string(),
    })])
}

/// `sequence.delete`: the sequence and every reference to it, never the
/// song's last sequence.
pub(crate) fn delete(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let seq = seq_of(id, doc, args)?;
    if doc.sequences().len() <= 1 {
        return Err(model(LAST_SEQUENCE));
    }
    Ok(vec![Command::Sequence(SequenceCmd::Delete {
        seq,
        delete_references: true,
    })])
}

/// `sequence.set_comment`: the comment as given (empty clears it).
pub(crate) fn set_comment(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let seq = seq_of(id, doc, args)?;
    let comment = need_text(id, args, "text")?.to_string();
    Ok(vec![Command::Sequence(SequenceCmd::SetComment {
        seq,
        comment,
    })])
}

/// `sequence.set_key_slot`: number key 0-9 with no modifier, or none.
/// Another sequence's slot is refused.
pub(crate) fn set_key_slot(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let seq = seq_of(id, doc, args)?;
    let slot = match args.iter().find(|(n, _)| n == "slot") {
        Some((_, ArgValue::Text(t))) if t == registry::NULL_TEXT => None,
        Some((_, ArgValue::Int(n))) if (0..=KEY_SLOT_MAX).contains(n) => Some(KeySlot {
            key: n.to_string(),
            modifiers: 0,
        }),
        _ => {
            return Err(model(format!(
                "{id}: `slot` must be 0 to {KEY_SLOT_MAX}, or null"
            )));
        }
    };
    if let Some(k) = &slot
        && doc
            .sequences()
            .values()
            .any(|s| s.id != seq && s.keyboard_slot.as_ref() == Some(k))
    {
        return Err(model(format!("{id}: `slot` is another sequence's")));
    }
    Ok(vec![Command::Sequence(SequenceCmd::SetKeyboardSlot {
        seq,
        slot,
    })])
}
