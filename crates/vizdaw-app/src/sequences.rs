//! The Sequences pane's model: its two sections, the user's saved order
//! and choosing a sequence (slice 10n; Swift `SequenceOrder`,
//! `DocumentModel+Sequences` and `SequenceSidebar`).

use std::collections::{HashMap, HashSet};

use vizdaw_ffi::SequenceTemplate;
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::snapshot::{KeySlotRow, SeqRow};

use crate::DocumentModel;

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
    let Some(slot) = slot else {
        return String::new();
    };
    let mut s = String::new();
    for (bit, glyph) in [(2, '⌃'), (4, '⌥'), (1, '⇧'), (8, '⌘')] {
        if slot.modifiers & bit != 0 {
            s.push(glyph);
        }
    }
    if slot.key.chars().count() == 1 {
        s.push_str(&slot.key.to_uppercase());
    } else {
        s.push_str(&slot.key);
    }
    s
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
        let before: HashSet<u64> = self.snapshot().sequences.iter().map(|q| q.id).collect();
        let name = self.unique_name("Sequence");
        if !self.change(|s| s.new_sequence_from_template(name, template)) {
            return;
        }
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
