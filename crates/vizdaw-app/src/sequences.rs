//! The Sequences pane's model: its two sections, the user's saved order
//! and choosing a sequence (slice 10n; Swift `SequenceOrder`,
//! `DocumentModel+Sequences` and `SequenceSidebar`).

use std::collections::HashMap;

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
