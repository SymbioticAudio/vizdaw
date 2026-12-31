//! References and the Sequence commands (Swift `M/EditorModel+References.swift`,
//! `M/EditorModel.swift:428-438`, `M/ControlCommands.swift:674-683` and
//! `S/AppCommands.swift:259-262`): Make Reference from the selection or a
//! block, copy, flatten and re-point, the parameters draft, opening a
//! reference and Back.

use core_control::ControlError;
use core_control::registry::ArgValue;
use vizdaw_ffi::blocks::BlockRow;
use vizdaw_ffi::edit::{EditCommand, LaneRef, ReferenceEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::snapshot::SeqRow;

use crate::arrangement::PPQ;
use crate::commands::{Ran, check_names, failed, ran, unavailable};
use crate::document::DocumentModel;

/// The registry IDs of the Sequence commands `run` handles.
pub const SEQUENCE_COMMANDS: [&str; 2] = ["sequence.make_reference", "sequence.back"];

/// Make Reference with no time range selected.
pub const NEEDS_RANGE: &str = "Select a time range in the ruler (or a block) first.";
/// Make Reference with no sequence shown, or a drag open.
pub const MAKE_UNAVAILABLE: &str = "Select a sequence and finish the drag first.";
/// Make Reference refused with no word from the core.
pub const MAKE_REFUSED: &str = "Make Reference was refused.";
/// Back with an empty trail.
pub const NO_PARENT: &str = "There is no parent sequence to go back to.";
/// The Back button's help.
pub const BACK_HELP: &str = "Back to the sequence this reference sits in";

/// A reference's per-use parameters as the sheet edits them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceDraft {
    pub event: u64,
    /// Use the referenced sequence's own length.
    pub use_sequence_length: bool,
    /// Per-use length in quarter notes (when not the sequence's length).
    pub length_beats: i64,
    /// Repeat the sequence until the per-use length is filled.
    pub fill: bool,
    pub loops: i64,
    pub transpose: i64,
}

impl ReferenceDraft {
    /// The draft of reference row `row`.
    pub fn of(row: &EventRow) -> Self {
        ReferenceDraft {
            event: row.id,
            use_sequence_length: row.ref_length.is_none(),
            length_beats: (row.ref_length.unwrap_or(row.duration) / PPQ).max(1),
            fill: row.ref_loops == 0,
            loops: i64::from(row.ref_loops).max(1),
            transpose: i64::from(row.ref_transpose),
        }
    }

    /// The edit that writes the draft back.
    pub fn command(&self) -> EditCommand {
        EditCommand::Reference {
            edit: ReferenceEdit::SetParams {
                event: self.event,
                length: (!self.use_sequence_length).then(|| self.length_beats.max(1) * PPQ),
                loop_count: if self.fill {
                    0
                } else {
                    u32::try_from(self.loops.max(1)).unwrap_or(u32::MAX)
                },
                transpose: self.transpose.clamp(i64::from(i8::MIN), i64::from(i8::MAX)) as i8,
            },
        }
    }
}

/// Sequences a reference may point to instead of `excluding`.
pub fn re_point_targets(excluding: Option<u64>, rows: &[SeqRow]) -> Vec<SeqRow> {
    rows.iter()
        .filter(|r| Some(r.id) != excluding)
        .cloned()
        .collect()
}

impl DocumentModel {
    /// Moves the selected tracks' events in the selection's range into a
    /// new sequence and puts one reference in their place (rounded to
    /// bars). Without a range, the status says so.
    pub fn make_reference_from_selection(&mut self, seq: u64) -> bool {
        let sel = self.acted_selection();
        if sel.time_range.is_none() || !sel.lanes.iter().any(|l| l.seq == seq) {
            self.set_status(Some(NEEDS_RANGE.into()));
            return false;
        }
        self.edit_in_sight(EditCommand::Reference {
            edit: ReferenceEdit::FromSelection {
                seq,
                per_lane: false,
                round_to_bars: true,
                loop_count: 1,
            },
        })
    }

    /// A block's content becomes a reference: the block's range (at least
    /// a tick) on that one track is selected first.
    pub fn make_reference_from_block(&mut self, lane: u64, block: &BlockRow) -> bool {
        let Some(seq) = self.selected_seq() else {
            return false;
        };
        self.set_selection(SelectionRow {
            time_range: Some(TickRange {
                start: block.start,
                end: block.end.max(block.start + 1),
            }),
            lanes: vec![LaneRef { seq, lane }],
            events: vec![],
        });
        self.make_reference_from_selection(seq)
    }

    pub fn make_private_copy(&mut self, event: u64) {
        self.edit(EditCommand::Reference {
            edit: ReferenceEdit::MakePrivateCopy { event },
        });
    }

    pub fn flatten_reference(&mut self, event: u64) {
        self.edit(EditCommand::Reference {
            edit: ReferenceEdit::Flatten { event },
        });
    }

    pub fn re_point(&mut self, event: u64, target: u64) {
        self.edit(EditCommand::Reference {
            edit: ReferenceEdit::RePoint { event, target },
        });
    }

    /// Opens the parameters draft for a reference block of track `lane`.
    pub fn edit_reference(&mut self, lane: u64, block: &BlockRow) {
        // A draft left by an earlier sheet must never be reused for this block.
        self.reference_draft = None;
        let (Some(seq), Some(id)) = (self.selected_seq(), block.events.first()) else {
            return;
        };
        let rows = self.lane_events_read(seq, lane).rows;
        if let Some(row) = rows
            .iter()
            .find(|r| r.id == *id && r.kind == EventKindRow::Reference)
        {
            self.reference_draft = Some(ReferenceDraft::of(row));
        }
    }

    pub fn reference_draft(&self) -> Option<&ReferenceDraft> {
        self.reference_draft.as_ref()
    }

    pub fn set_reference_draft(&mut self, d: Option<ReferenceDraft>) {
        self.reference_draft = d;
    }

    /// Sends the draft and closes it. Whether the edit applied.
    pub fn commit_reference(&mut self) -> bool {
        let Some(d) = self.reference_draft.take() else {
            return false;
        };
        self.edit(d.command())
    }

    /// Shows the sequence a reference block plays, remembering this one
    /// for Back.
    pub fn open_reference(&mut self, block: &BlockRow) {
        let (Some(target), Some(current)) = (block.ref_seq, self.selected_seq()) else {
            return;
        };
        self.navigation.push(current);
        self.select(Some(target));
    }

    /// Back to the sequence the last opened reference sat in. A parent
    /// that is gone is skipped.
    pub fn back(&mut self) {
        while let Some(parent) = self.navigation.pop() {
            if self.snapshot().sequences.iter().any(|q| q.id == parent) {
                self.select(Some(parent));
                return;
            }
        }
    }

    /// The sequences Back returns through, nearest last.
    pub fn navigation(&self) -> &[u64] {
        &self.navigation
    }

    /// The Back button's title: "◀ " and the name of the nearest parent
    /// still there, the one Back would open.
    pub fn back_title(&self) -> Option<String> {
        let rows = &self.snapshot().sequences;
        let q = self
            .navigation
            .iter()
            .rev()
            .find_map(|p| rows.iter().find(|q| q.id == *p))?;
        Some(format!("◀ {}", q.name))
    }
}

/// Whether `id` can run on `doc` now (its menu item is enabled).
pub fn enabled(id: &str, doc: &DocumentModel) -> bool {
    match id {
        "sequence.make_reference" => doc.selected_seq().is_some() && !doc.gesture_open(),
        "sequence.back" => !doc.navigation().is_empty(),
        _ => false,
    }
}

/// Make Reference's explicit targets (gap slice Task 14): all four, or
/// none for the selection.
const MAKE_TARGETS: [&str; 4] = ["seq", "lanes", "start", "end"];

/// Runs Sequence command `id` on `doc`. Back takes no parameters; Make
/// Reference takes none (the selection, as the menu) or all of `seq`,
/// `lanes`, `start` and `end`, which build through the translator table
/// as Co-Producer's preview does (gap slice Task 14). A partly named form
/// is refused: it never falls back to the selection.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    match id {
        "sequence.make_reference" if !args.is_empty() => {
            if let Some(missing) = MAKE_TARGETS
                .iter()
                .find(|p| !args.iter().any(|(n, _)| n == *p))
            {
                return Err(ControlError::params(
                    id,
                    format!(
                        "`{missing}` is missing: give `seq`, `lanes`, `start` and `end` together, or none for the selection"
                    ),
                ));
            }
            return crate::translated_commands::explicit(id, args, doc);
        }
        "sequence.make_reference" => {
            let Some(seq) = doc.selected_seq().filter(|_| !doc.gesture_open()) else {
                return Err(unavailable(MAKE_UNAVAILABLE));
            };
            if !doc.make_reference_from_selection(seq) {
                return Err(failed(doc.status().unwrap_or(MAKE_REFUSED)));
            }
        }
        _ => {
            if doc.navigation().is_empty() {
                return Err(unavailable(NO_PARENT));
            }
            doc.back();
        }
    }
    Ok(ran(doc))
}
