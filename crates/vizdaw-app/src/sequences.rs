//! The Sequences pane's model: its two sections, the user's saved order
//! and choosing a sequence (slice 10n; Swift `SequenceOrder`,
//! `DocumentModel+Sequences` and `SequenceSidebar`).

use std::collections::{HashMap, HashSet};

use core_control::ControlError;
use core_control::bindings::{Chord, Keymap};
use core_control::registry::{self, ArgValue};
use vizdaw_ffi::SequenceTemplate;
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::snapshot::{KeySlotRow, SeqRow};
use vizdaw_ffi::step::StepInputRow;

use crate::DocumentModel;
use crate::alerts::AlertItem;
use crate::commands::{Ran, check_names, from_viz, number, ran, wait_refusal};

/// The first section's heading.
pub const TOP_LEVEL: &str = "Top-level";
/// The second section's heading.
pub const USED_AS_REFERENCE: &str = "Used as reference";

/// The pane's two sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    TopLevel,
    Referenced,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::TopLevel => TOP_LEVEL,
            Section::Referenced => USED_AS_REFERENCE,
        }
    }
}

/// `rows` in the user's order: IDs listed in `order` first, in that order
/// (the first rank of a repeated ID wins); the rest after them by ID.
/// Stale IDs are ignored.
pub fn sorted(rows: &[SeqRow], order: &[u64]) -> Vec<SeqRow> {
    let mut rank: HashMap<u64, usize> = HashMap::new();
    for (i, id) in order.iter().enumerate() {
        rank.entry(*id).or_insert(i);
    }
    let mut out = rows.to_vec();
    out.sort_by_key(|r| match rank.get(&r.id) {
        Some(&i) => (0, i as u64),
        None => (1, r.id),
    });
    out
}

/// The full order after a section showing `visible` (IDs in display order)
/// moved the rows at `from` to `to` (the `onMove` convention: `to` counts
/// positions before the move); rows outside the section keep their places.
pub fn moved(
    all: &[SeqRow],
    order: &[u64],
    visible: &[u64],
    from: &[usize],
    to: usize,
) -> Vec<u64> {
    let mut source: Vec<usize> = from.to_vec();
    source.sort_unstable();
    source.dedup();
    let moving: Vec<u64> = source
        .iter()
        .filter_map(|&i| visible.get(i).copied())
        .collect();
    let mut rest: Vec<u64> = visible
        .iter()
        .enumerate()
        .filter(|(i, _)| !source.contains(i))
        .map(|(_, id)| *id)
        .collect();
    let at = to - source.iter().filter(|&&i| i < to).count().min(to);
    let at = at.min(rest.len());
    rest.splice(at..at, moving);
    let mut next = rest.into_iter();
    sorted(all, order)
        .iter()
        .map(|row| {
            if visible.contains(&row.id) {
                next.next().unwrap_or(row.id)
            } else {
                row.id
            }
        })
        .collect()
}

/// A keyboard slot as menus show it ("⌃⌥⇧⌘A").
pub fn key_slot_text(slot: Option<&KeySlotRow>) -> String {
    slot.map_or_else(String::new, |s| {
        core_control::bindings::slot_text(&s.key, s.modifiers)
    })
}

impl DocumentModel {
    /// The top-level sequences in the user's order.
    pub fn top_level(&self) -> Vec<SeqRow> {
        self.section_rows(true)
    }

    /// The sequences used as references, in the user's order.
    pub fn referenced(&self) -> Vec<SeqRow> {
        self.section_rows(false)
    }

    fn section_rows(&self, top: bool) -> Vec<SeqRow> {
        let rows: Vec<SeqRow> = self
            .snapshot()
            .sequences
            .iter()
            .filter(|q| q.top_level == top)
            .cloned()
            .collect();
        sorted(&rows, &self.layout().sequence_order)
    }

    /// Rows `from` of a section moved to `to`, stored in the layout.
    pub fn move_sequences(&mut self, section: &[SeqRow], from: &[usize], to: usize) {
        let visible: Vec<u64> = section.iter().map(|r| r.id).collect();
        let order = moved(
            &self.snapshot().sequences,
            &self.layout().sequence_order,
            &visible,
            from,
            to,
        );
        self.update_layout(|l| l.sequence_order = order);
    }

    /// Shows a sequence picked in the pane; the reference trail starts
    /// over.
    pub fn choose(&mut self, seq: Option<u64>) {
        self.navigation.clear();
        self.select(seq);
    }
}

/// The pane's New menu heading.
pub const NEW_SEQUENCE: &str = "New Sequence";
/// The text-editing owner of the rename field.
pub const RENAME_OWNER: &str = "sequence-name";

impl DocumentModel {
    pub fn duplicate_sequence(&mut self, seq: u64) {
        self.edit(EditCommand::Sequence {
            edit: SequenceEdit::Duplicate { seq },
        });
    }

    /// `base n` with the smallest n (from 1) that no sequence has.
    pub fn unique_name(&self, base: &str) -> String {
        let taken: HashSet<&str> = self
            .snapshot()
            .sequences
            .iter()
            .map(|q| q.name.as_str())
            .collect();
        (1..)
            .map(|n| format!("{base} {n}"))
            .find(|name| !taken.contains(name.as_str()))
            .unwrap_or_default()
    }

    /// A new sequence from `template` (one undo step), then shown.
    pub fn new_sequence(&mut self, template: SequenceTemplate) {
        let before = self.sequence_ids();
        let name = self.unique_name("Sequence");
        if !self.change(|s| s.new_sequence_from_template(name, template)) {
            return;
        }
        self.show_new_sequence(&before);
    }

    fn sequence_ids(&self) -> HashSet<u64> {
        self.snapshot().sequences.iter().map(|q| q.id).collect()
    }

    /// Shows the sequence that is not one of `before`, if there is one.
    fn show_new_sequence(&mut self, before: &HashSet<u64>) {
        let made = self
            .snapshot()
            .sequences
            .iter()
            .find(|q| !before.contains(&q.id))
            .map(|q| q.id);
        if let Some(id) = made {
            self.choose(Some(id));
        }
    }

    pub fn begin_rename(&mut self, seq: u64) {
        self.rename_draft = self
            .snapshot()
            .sequences
            .iter()
            .find(|q| q.id == seq)
            .map(|q| q.name.clone())
            .unwrap_or_default();
        self.renaming_seq = Some(seq);
        self.begin_text_editing(RENAME_OWNER);
    }

    pub fn rename_draft(&self) -> &str {
        &self.rename_draft
    }

    pub fn set_rename_draft(&mut self, text: &str) {
        self.rename_draft = text.to_owned();
    }

    pub fn renaming_seq(&self) -> Option<u64> {
        self.renaming_seq
    }

    pub fn cancel_rename(&mut self) {
        self.renaming_seq = None;
        self.end_text_editing(RENAME_OWNER);
    }

    /// Ends the rename; a blank or unchanged name sends nothing.
    pub fn commit_rename(&mut self) {
        self.end_text_editing(RENAME_OWNER);
        let Some(seq) = self.renaming_seq.take() else {
            return;
        };
        let name = self.rename_draft.trim().to_owned();
        let current = self
            .snapshot()
            .sequences
            .iter()
            .find(|q| q.id == seq)
            .map(|q| q.name.as_str());
        if name.is_empty() || current == Some(name.as_str()) {
            return;
        }
        self.edit(EditCommand::Sequence {
            edit: SequenceEdit::Rename { seq, name },
        });
    }

    /// Deletes an unused sequence at once; a used one waits for
    /// [`DocumentModel::confirm_delete`] (its references go too).
    pub fn request_delete(&mut self, seq: u64) {
        let uses = self
            .snapshot()
            .sequences
            .iter()
            .find(|q| q.id == seq)
            .map_or(0, |q| q.use_count);
        if uses > 0 {
            self.pending_delete = Some(seq);
        } else {
            self.edit(EditCommand::Sequence {
                edit: SequenceEdit::Delete {
                    seq,
                    delete_references: false,
                },
            });
        }
    }

    pub fn pending_delete(&self) -> Option<u64> {
        self.pending_delete
    }

    pub fn cancel_delete(&mut self) {
        self.pending_delete = None;
    }

    pub fn confirm_delete(&mut self) {
        let Some(seq) = self.pending_delete.take() else {
            return;
        };
        self.edit(EditCommand::Sequence {
            edit: SequenceEdit::Delete {
                seq,
                delete_references: true,
            },
        });
    }
}

/// The text-editing owner of the comment field.
pub const COMMENT_OWNER: &str = "sequence-comment";
/// The text-editing owner of the keyboard slot field.
pub const SLOT_OWNER: &str = "sequence-slot";

/// A sequence's comment being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentDraft {
    pub seq: u64,
    pub text: String,
}

/// A sequence's keyboard slot being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySlotDraft {
    pub seq: u64,
    pub key: String,
    pub shift: bool,
    pub control: bool,
    pub option: bool,
    pub command: bool,
    /// Why the slot was refused, while the draft stays open.
    pub problem: Option<String>,
}

impl KeySlotDraft {
    /// The slot typed: the trimmed key with its modifier bits (shift 1,
    /// control 2, option 4, command 8); `None` when the key is empty.
    pub fn slot(&self) -> Option<KeySlotRow> {
        let key = self.key.trim();
        if key.is_empty() {
            return None;
        }
        let modifiers = u8::from(self.shift)
            | u8::from(self.control) << 1
            | u8::from(self.option) << 2
            | u8::from(self.command) << 3;
        Some(KeySlotRow {
            key: key.to_owned(),
            modifiers,
        })
    }
}

/// What a refused slot says: the slot as menus show it, and the command
/// (by its title) that already has the key.
pub fn clash_message(slot: &KeySlotRow, holder: &str) -> String {
    core_control::bindings::clash_message(&slot.key, slot.modifiers, holder)
}

/// The first sequence whose keyboard slot is `chord`.
pub fn slot_at(chord: Chord, sequences: &[SeqRow]) -> Option<u64> {
    sequences
        .iter()
        .find(|q| {
            q.keyboard_slot
                .as_ref()
                .and_then(|s| Chord::of_slot(&s.key, s.modifiers & 15))
                == Some(chord)
        })
        .map(|q| q.id)
}

impl DocumentModel {
    pub fn begin_comment(&mut self, seq: u64) {
        let text = self
            .snapshot()
            .sequences
            .iter()
            .find(|q| q.id == seq)
            .map(|q| q.comment.clone())
            .unwrap_or_default();
        self.comment_draft = Some(CommentDraft { seq, text });
        self.begin_text_editing(COMMENT_OWNER);
    }

    pub fn comment_draft(&self) -> Option<&CommentDraft> {
        self.comment_draft.as_ref()
    }

    pub fn set_comment_text(&mut self, text: &str) {
        if let Some(d) = self.comment_draft.as_mut() {
            d.text = text.to_owned();
        }
    }

    pub fn cancel_comment(&mut self) {
        self.comment_draft = None;
        self.end_text_editing(COMMENT_OWNER);
    }

    /// Sends the comment as typed.
    pub fn commit_comment(&mut self) {
        self.end_text_editing(COMMENT_OWNER);
        let Some(d) = self.comment_draft.take() else {
            return;
        };
        self.edit(EditCommand::Sequence {
            edit: SequenceEdit::SetComment {
                seq: d.seq,
                comment: d.text,
            },
        });
    }

    pub fn begin_slot(&mut self, seq: u64) {
        let slot = self
            .snapshot()
            .sequences
            .iter()
            .find(|q| q.id == seq)
            .and_then(|q| q.keyboard_slot.clone());
        let m = slot.as_ref().map_or(0, |s| s.modifiers);
        self.slot_draft = Some(KeySlotDraft {
            seq,
            key: slot.map(|s| s.key).unwrap_or_default(),
            shift: m & 1 != 0,
            control: m & 2 != 0,
            option: m & 4 != 0,
            command: m & 8 != 0,
            problem: None,
        });
        self.begin_text_editing(SLOT_OWNER);
    }

    pub fn slot_draft(&self) -> Option<&KeySlotDraft> {
        self.slot_draft.as_ref()
    }

    pub fn set_slot_draft(&mut self, d: KeySlotDraft) {
        self.slot_draft = Some(d);
    }

    pub fn cancel_slot(&mut self) {
        self.slot_draft = None;
        self.end_text_editing(SLOT_OWNER);
    }

    /// Sets the slot; a key that is a command's is refused and the draft
    /// stays open saying why. An empty key clears the slot.
    pub fn commit_slot(&mut self, keys: &Keymap) {
        let Some(mut d) = self.slot_draft.take() else {
            return;
        };
        let slot = d.slot();
        if let Some(slot) = &slot {
            if let Some(holder) = keys.slot_clash(&slot.key, slot.modifiers) {
                d.problem = Some(clash_message(slot, holder));
                self.slot_draft = Some(d);
                return;
            }
        }
        self.end_text_editing(SLOT_OWNER);
        self.edit(EditCommand::Sequence {
            edit: SequenceEdit::SetKeyboardSlot { seq: d.seq, slot },
        });
    }

    /// A sequence's keyboard slot was pressed: with step entry on it
    /// enters a reference to the sequence; otherwise the sequence is shown
    /// and plays from its start. A refusal's message is the `Err`.
    pub fn press_slot(&mut self, seq: u64) -> Result<(), String> {
        if self.step_entry_on() {
            return self
                .step_input(StepInputRow::Reference { seq })
                .map_err(|e| e.message);
        }
        self.choose(Some(seq));
        self.start_playing(Some(0), None)
            .map_err(|e| AlertItem::from_error(&e, "").message)
    }
}

/// The sequence adds the control channel runs (gap slice Task 10, H4):
/// both take named targets, so no key runs them.
pub const SEQUENCE_ADDS: &[&str] = &["sequence.new", "sequence.duplicate"];

/// Runs `sequence.new` or `sequence.duplicate` with the channel's `args`
/// through the pane's own paths: New from Template (the shown sequence
/// stays) and Duplicate. A parameter it does not take, an unknown
/// sequence or a bad name is refused before any call, as is an open drag
/// or a recording; the core's refusal is the answer.
pub fn run_add(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    let known = |doc: &DocumentModel, name: &str| -> Result<Option<u64>, ControlError> {
        let Some(seq) = number(id, args, name)? else {
            return Ok(None);
        };
        if doc.snapshot().sequences.iter().any(|q| q.id == seq) {
            Ok(Some(seq))
        } else {
            Err(ControlError::params(
                id,
                format!("`{name}` names no sequence"),
            ))
        }
    };
    let text = |name: &str| {
        args.iter().find_map(|(n, v)| match v {
            ArgValue::Text(t) if n == name => Some(t.as_str()),
            _ => None,
        })
    };
    if id == "sequence.duplicate" {
        let seq = known(doc, "seq")?
            .ok_or_else(|| ControlError::params(id, "give the sequence's `seq`"))?;
        if let Some(e) = wait_refusal(doc) {
            return Err(e);
        }
        let result = doc.session().edit(EditCommand::Sequence {
            edit: SequenceEdit::Duplicate { seq },
        });
        doc.apply_result(result).map_err(|e| from_viz(&e))?;
        return Ok(ran(doc));
    }
    let name = text("name")
        .and_then(core_model::lane::valid_name)
        .ok_or_else(|| {
            ControlError::params(
                id,
                "`name` cannot be empty or hold control or zero-width characters",
            )
        })?
        .to_owned();
    let from = known(doc, "from")?;
    let template = match (text("template"), from) {
        (Some("same_tracks"), Some(seq)) => SequenceTemplate::SameLanesAs { seq },
        (Some("same_tracks"), None) => {
            return Err(ControlError::params(id, "same_tracks needs `from`"));
        }
        (_, Some(_)) => {
            return Err(ControlError::params(id, "`from` is only for same_tracks"));
        }
        (Some("drum_kit"), None) => SequenceTemplate::DrumKit,
        (Some("empty"), None) => SequenceTemplate::Empty,
        _ => {
            return Err(ControlError::params(
                id,
                "`template` is empty, drum_kit or same_tracks",
            ));
        }
    };
    if let Some(e) = wait_refusal(doc) {
        return Err(e);
    }
    // Unlike the pane's New, the composer's shown sequence stays: an add
    // runs without the composer's yes.
    let result = doc.session().new_sequence_from_template(name, template);
    doc.apply_result(result).map_err(|e| from_viz(&e))?;
    Ok(ran(doc))
}

/// `sequence.set_key_slot`'s refusal of a slot the live keymap `keys`
/// holds (gap slice Task 10), in the Key Slot sheet's words; `None` for no
/// clash, `none` or arguments the core refuses anyway.
pub fn key_slot_refusal(args: &[(String, ArgValue)], keys: &Keymap) -> Option<ControlError> {
    let text = |name: &str| {
        args.iter().find_map(|(n, v)| match v {
            ArgValue::Text(t) if n == name => Some(t.as_str()),
            _ => None,
        })
    };
    let key = text("key")?.trim();
    if key == registry::NULL_TEXT {
        return None;
    }
    let modifiers = core_control::bindings::slot_modifiers(text("modifiers").unwrap_or("")).ok()?;
    let holder = keys.slot_clash(key, modifiers)?;
    Some(ControlError::new(
        core_control::ErrorCode::Failed,
        core_control::bindings::clash_message(key, modifiers, holder),
    ))
}
