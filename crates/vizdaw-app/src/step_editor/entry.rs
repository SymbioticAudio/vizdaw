//! Step entry with the cursor in a pattern (step sequencer design, "Pads
//! and keyboards"): a chord becomes hits in the rows that play its notes,
//! at the step under the cursor, and the cursor moves on by one step of the
//! selected row. Everywhere else step entry writes notes, in the core.
//!
//! The core's history keeps what every step did, but knows no hits: a step
//! taken here is a rest there, and what it changed is kept beside it.

use core_control::ControlError;
use core_model::command::event::note_name;
use core_model::pattern::{STRAIGHT, StepSize, swung};
use core_model::time::Tick;
use vizdaw_ffi::edit::{EditCommand, LaneRef};
use vizdaw_ffi::pattern::{
    PatternEdit, PatternRow, StepCell, StepRowRow, StepValueRow, pattern_of,
};
use vizdaw_ffi::step::{StepInputRow, StepKindRow, StepNoteRow, StepRecordRow, StepStateRow};

use super::model::{OpenPattern, row_ticks};
use crate::commands::failed;
use crate::document::{DocumentModel, plain_refusal};
use crate::editor::{DetailSlot, EditorTarget, PaneView};
use crate::track_flags::locked_text;

/// Delete Last Step on a hit whose pattern left the track, or is no more.
const MOVED: &str = "The pattern is on another track now, so its hit was not deleted.";
const GONE: &str = "The pattern is gone, so nothing was deleted.";
/// Tie in a pattern.
pub const NO_TIES: &str = "A pattern has no ties. Use Hit Length instead.";
/// The undo steps, named as the core names its own.
const ENTER: &str = "Step Entry";
const TAKE_BACK: &str = "Delete Last Step";
/// As many past steps as the core keeps.
const HISTORY: usize = 256;

/// A step that a hit changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Change {
    row: u64,
    step: u32,
    was: StepCell,
    now: StepCell,
}

/// What one step entered in a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hits {
    region: u64,
    changes: Vec<Change>,
}

/// Beside each past step of the core's history, the hits it was; `None`
/// for the steps that are the core's own.
#[derive(Debug, Clone, Default)]
pub(crate) struct Entered(Vec<Option<Hits>>);

impl Entered {
    /// The core took a step, or took one back, and has `steps` now.
    pub(crate) fn follow(&mut self, back: bool, steps: usize) {
        if back {
            self.0.pop();
        } else {
            self.0.push(None);
        }
        self.fit(steps);
    }

    /// Both forget the oldest steps first.
    fn fit(&mut self, steps: usize) {
        let extra = self.0.len().saturating_sub(steps);
        self.0.drain(..extra);
    }
}

/// One step's edits, one for each row.
fn edits(region: u64, changes: &[Change], back: bool) -> Vec<EditCommand> {
    let edit = |c: &Change| {
        let value = if back { c.was } else { c.now };
        PatternEdit::SetSteps {
            region,
            row: c.row,
            steps: vec![StepValueRow {
                step: c.step,
                value,
            }],
        }
    };
    let changed = changes.iter().filter(|c| c.was != c.now);
    changed
        .map(|c| EditCommand::Pattern { edit: edit(c) })
        .collect()
}

/// The chord `input` completes, as the core tells it: the last key held
/// goes up, or a whole one was typed.
fn chord(s: &StepStateRow, input: &StepInputRow) -> Option<Vec<StepNoteRow>> {
    let mut notes = match input {
        StepInputRow::NoteOff { pitch } if s.held == [*pitch] => s.chord.clone(),
        StepInputRow::Notes { notes } => notes.clone(),
        _ => return None,
    };
    notes.sort_by_key(|n| n.pitch);
    notes.dedup_by_key(|n| n.pitch);
    (!notes.is_empty()).then_some(notes)
}

/// The last step left a note of the track that ends at the cursor.
fn ties(s: &StepStateRow) -> bool {
    s.history.last().is_some_and(|r| {
        let notes = match &r.kind {
            StepKindRow::Notes { events } | StepKindRow::Tie { events, .. } => !events.is_empty(),
            StepKindRow::Rest | StepKindRow::Reference { .. } => false,
        };
        notes && r.tick.saturating_add(r.length) == s.tick
    })
}

/// Whether `cell` as step `step` of `row` is heard where the cursor at
/// `tick` is in it: the region's edge can cut the step, and swing can move
/// it over the edge.
fn heard(p: &OpenPattern, row: &StepRowRow, step: u32, cell: StepCell, tick: i64) -> bool {
    let mut alone = row.clone();
    for (i, c) in alone.steps.iter_mut().enumerate() {
        if i == step as usize {
            *c = cell;
        } else {
            c.velocity = 0;
        }
    }
    let size = StepSize::from(row.size);
    let swing = if size.is_triplet() {
        STRAIGHT
    } else {
        p.rows.swing
    };
    // From the row's first step, as the pattern counts. The row and its
    // swing are the same again after this many ticks, so a phase of any
    // size becomes a small one.
    let again = row_ticks(row) * StepSize::Eighth.ticks();
    let phase = p.rows.phase.rem_euclid(again);
    let due = (tick - p.start + phase).div_euclid(size.ticks()) * size.ticks();
    let (from, to) = (swung(due, swing), swung(due + size.ticks(), swing));
    let rows = PatternRow {
        rows: vec![alone],
        ..p.rows.clone()
    };
    let hits = pattern_of(&rows).hits(Tick(p.length));
    hits.iter().any(|h| (from..to).contains(&(h.at.0 + phase)))
}

impl DocumentModel {
    /// What `input` does with the cursor (`s.tick`) in a pattern of step
    /// entry's track; `None`: it is the core's.
    pub(crate) fn step_in_pattern(
        &mut self,
        t: LaneRef,
        s: &StepStateRow,
        input: &StepInputRow,
    ) -> Option<Result<(), ControlError>> {
        if let StepInputRow::DeleteLast = input {
            let last = self.step_entered().0.last()?.clone()?;
            return Some(self.take_back(t, s, &last));
        }
        let notes = chord(s, input);
        if notes.is_none() && !matches!(input, StepInputRow::Rest | StepInputRow::Tie) {
            return None;
        }
        // A note of the track that ends here can go on over the pattern.
        if matches!(input, StepInputRow::Tie) && ties(s) {
            return None;
        }
        // A song without a pattern reads nothing more.
        if !self.has_pattern() {
            return None;
        }
        let region = self.pattern_for_step(t, s.tick)?;
        let p = self.open_pattern(t.seq, t.lane, region)?;
        let mut next = s.clone();
        if matches!(input, StepInputRow::NoteOff { .. }) {
            next.held.clear();
            next.chord.clear();
        }
        Some(match (input, notes) {
            (StepInputRow::Tie, _) => Err(failed(NO_TIES)),
            (_, Some(notes)) => self.enter_hits(&p, next, &notes),
            _ => self.step_on(&p, next, None),
        })
    }

    /// The pattern that takes what is played at `tick`: the one a Step
    /// Editor shows, else one without an ordinary region over it, which
    /// takes the notes as it does in the other editors.
    fn pattern_for_step(&self, t: LaneRef, tick: i64) -> Option<u64> {
        let here = self.lane_patterns(t.seq, t.lane);
        let here = here.regions().iter();
        let shown = here
            .filter(|r| r.start <= tick && tick < r.end)
            .filter(|r| self.slots_on(r.region).into_iter().any(|s| self.on_view(s)))
            .max_by_key(|r| r.start);
        shown
            .map(|r| r.region)
            .or_else(|| self.pattern_refusing(t.seq, t.lane, tick))
    }

    /// `slot` is on screen: the pane can be hidden, or show something else.
    fn on_view(&self, slot: DetailSlot) -> bool {
        let bottom = &self.layout().views.current().bottom;
        slot != DetailSlot::Pane || (bottom.shown && bottom.view == PaneView::Editor)
    }

    /// The chord as hits: all of them, or none when a note has no row or
    /// its hit would not be heard at the cursor.
    fn enter_hits(
        &mut self,
        p: &OpenPattern,
        next: StepStateRow,
        notes: &[StepNoteRow],
    ) -> Result<(), ControlError> {
        // Hits that change no step are no edit for the core to refuse. The
        // caller says it.
        if self.lane_locked(p.seq, p.lane) {
            let lanes = self.lane_rows(p.seq);
            let name = lanes.iter().find(|l| l.id == p.lane).map(|l| &l.name);
            return Err(failed(locked_text(name.map_or("", |n| n))));
        }
        let selected = self.entry_row(p);
        let mut changes = Vec::with_capacity(notes.len());
        for n in notes {
            let mut rows = p.rows.rows.iter().filter(|r| r.note == n.pitch);
            // Of several rows with the note, the selected one.
            let row = rows
                .clone()
                .find(|r| Some(r.id) == selected)
                .or_else(|| rows.next())
                .ok_or_else(|| {
                    failed(format!(
                        "No row plays {}. Add one first.",
                        note_name(n.pitch)
                    ))
                })?;
            let step = p.step_at(row, next.tick);
            let Some(&was) = row.steps.get(step as usize) else {
                continue;
            };
            let now = StepCell {
                velocity: n.velocity.max(1),
                repeats: if was.velocity > 0 { was.repeats } else { 1 },
            };
            if !heard(p, row, step, now, next.tick) {
                return Err(failed(format!(
                    "{}'s step here starts outside the pattern's region, so it would not be \
                     heard. Move the playhead first.",
                    row.name
                )));
            }
            changes.push(Change {
                row: row.id,
                step,
                was,
                now,
            });
        }
        self.change_hits(ENTER, edits(p.region, &changes, false))?;
        let hits = Hits {
            region: p.region,
            changes,
        };
        self.step_on(p, next, Some(hits))
    }

    /// The cursor moves on by one step of the selected row.
    fn step_on(
        &mut self,
        p: &OpenPattern,
        mut next: StepStateRow,
        hits: Option<Hits>,
    ) -> Result<(), ControlError> {
        let selected = self.entry_row(p).and_then(|id| p.row(id));
        let row = selected.or(p.rows.rows.first());
        let length = row.map_or(0, |r| StepSize::from(r.size).ticks());
        let tick = next.tick;
        next.history.push(StepRecordRow {
            tick,
            length,
            kind: StepKindRow::Rest,
        });
        let extra = next.history.len().saturating_sub(HISTORY);
        next.history.drain(..extra);
        next.tick = tick.saturating_add(length);
        let steps = next.history.len();
        let entered = self.step_entered_mut();
        entered.0.push(hits);
        entered.fit(steps);
        self.step_note(None);
        self.step_moved(next, (p.region, tick))
    }

    /// Delete Last Step on hits: each step they changed is as it was,
    /// unless something else changed it since. With the pattern gone from
    /// the track nothing is, the cursor stays, and the step is forgotten:
    /// the one before it can still be taken back.
    fn take_back(&mut self, t: LaneRef, s: &StepStateRow, last: &Hits) -> Result<(), ControlError> {
        let mut next = s.clone();
        let record = next.history.pop();
        let to = record.map_or(s.tick, |r| r.tick);
        let Some(p) = self.open_pattern(t.seq, t.lane, last.region) else {
            let was = EditorTarget::Region {
                seq: t.seq,
                lane: t.lane,
                region: last.region,
            };
            let moved = self.kept_step_target(was).is_some();
            self.step_entered_mut().0.pop();
            self.set_step_state(next);
            return Err(failed(if moved { MOVED } else { GONE }));
        };
        let mut changes = last.changes.clone();
        changes.retain(|c| {
            let row = p.row(c.row);
            row.and_then(|r| r.steps.get(c.step as usize)) == Some(&c.now)
        });
        self.change_hits(TAKE_BACK, edits(last.region, &changes, true))?;
        self.step_entered_mut().0.pop();
        next.tick = to;
        self.step_note(None);
        self.step_moved(next, (last.region, to))
    }

    /// `cmds` as one undo step; none is no step.
    fn change_hits(&mut self, label: &str, cmds: Vec<EditCommand>) -> Result<(), ControlError> {
        if cmds.is_empty() || self.change(|s| s.edit_all(label, cmds)) {
            return Ok(());
        }
        let why = self.status().map(plain_refusal).unwrap_or_default();
        Err(failed(why))
    }

    /// Step entry is in state `next`: the cursor goes there, and the Step
    /// Editors on the pattern show the bar of `at` (region, tick), where
    /// something happened.
    fn step_moved(
        &mut self,
        next: StepStateRow,
        (region, tick): (u64, i64),
    ) -> Result<(), ControlError> {
        let to = next.tick;
        self.set_step_state(next);
        let moved = self.move_to(to);
        for slot in self.slots_on(region) {
            if let Some(bar) = self.step_bar_at(slot, tick) {
                self.show_step_bar(slot, bar);
            }
        }
        moved.map_err(|e| crate::commands::from_viz(&e))
    }

    /// The Step Editors on pattern `region`, the one used last first.
    fn slots_on(&self, region: u64) -> Vec<DetailSlot> {
        let shows = |s: &DetailSlot| {
            self.step_showing_in(*s)
                && self.detail_in(*s).is_some_and(
                    |d| matches!(d.target, EditorTarget::Region { region: r, .. } if r == region),
                )
        };
        let used = self.step_command_slot().filter(shows);
        let others = self.slot_states().into_keys();
        let others = others.filter(|s| Some(*s) != used && shows(s));
        used.into_iter().chain(others).collect()
    }

    /// The row selected in the Step Editor on `p`, used last.
    fn entry_row(&self, p: &OpenPattern) -> Option<u64> {
        let slot = self.slots_on(p.region).into_iter().next()?;
        self.step_view(slot).map(|v| v.row)
    }
}
