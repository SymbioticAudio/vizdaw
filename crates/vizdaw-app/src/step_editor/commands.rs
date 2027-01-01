//! The pattern commands on what the Step Editor has selected: the ones that
//! are the editor's own, and the explicit ones of step sequencer plan Task
//! 7, which without their region and row mean the selected ones here. They
//! act on the Step Editor used last.

use core_control::registry::{self, ArgValue};
use core_control::{ControlError, pattern};
use core_model::pattern::{MAX_REPEATS, MAX_STEPS, StepSize};
use vizdaw_ffi::edit::EditCommand;
use vizdaw_ffi::pattern::{PatternEdit, PatternRow, StepCell, StepRowRow, StepValueRow, velocity7};

use super::model::{OpenPattern, Show, loses, switched};
use super::{LowerLane, StepEditorView, step_name};
use crate::arrangement::MeterBars;
use crate::clipboard::EditPane;
use crate::commands::{Ran, check_names, failed, from_viz, number, on_flag, ran, unavailable};
use crate::document::{DocumentModel, plain_refusal, sentences};
use crate::editor::{DetailEditorKind, DetailSlot, EditorTarget, GESTURE_OPEN, TornId};
use crate::pattern_commands::GET;

/// A command on the selected step or row with no pattern open.
pub const NO_EDITOR: &str = "Open a pattern in the Step Editor first.";
const NO_TRACK: &str = "Select a MIDI or instrument track first.";
const NO_REGION: &str = "Select a MIDI region first.";
const REFUSED: &str = "The edit was refused.";

/// How much louder or softer one press makes a step.
const VELOCITY_STEP: u8 = 5;
const SWING: std::ops::RangeInclusive<u8> = 50..=75;
/// How many bars a new pattern has when no time is selected.
const NEW_BARS: i64 = 4;

const SELECT: &str = "pattern.select";
const TOGGLE: &str = "pattern.toggle_step";
pub(super) const CREATE: &str = "pattern.create";
const FROM_NOTES: &str = "pattern.from_notes";
const ADD_ROW: &str = "pattern.add_row";
const SET_ROW: &str = "pattern.set_row";
const NO_OFFER: &str = "This editor has no place for a new pattern.";

type Args = Vec<(String, ArgValue)>;

/// `id` is a pattern command.
pub fn is_command(id: &str) -> bool {
    pattern::IDS.contains(&id)
}

/// `id` looks round in the editor, and changes nothing.
fn is_view(id: &str) -> bool {
    matches!(
        id,
        SELECT
            | "pattern.next_row"
            | "pattern.previous_row"
            | "pattern.next_step"
            | "pattern.previous_step"
            | "pattern.next_bar"
            | "pattern.previous_bar"
            | "pattern.show_repeats"
    )
}

/// Whether a held key runs `id` again at the key-repeat rate: what moves
/// the selection, a velocity or the repeats. What turns on and off runs
/// once per press.
pub fn repeats(id: &str) -> bool {
    matches!(
        id,
        "pattern.next_row"
            | "pattern.previous_row"
            | "pattern.next_step"
            | "pattern.previous_step"
            | "pattern.next_bar"
            | "pattern.previous_bar"
            | "pattern.velocity_up"
            | "pattern.velocity_down"
            | "pattern.repeats_up"
            | "pattern.repeats_down"
    )
}

/// The pattern open in the Step Editor used last, and what is selected.
struct Selected {
    slot: DetailSlot,
    pattern: Box<OpenPattern>,
    view: StepEditorView,
}

impl Selected {
    fn of(d: &DocumentModel) -> Option<Selected> {
        let slot = d.step_command_slot()?;
        let pattern = d.step_pattern(slot)?;
        let view = d.fitted_view(slot, &pattern)?;
        Some(Selected {
            slot,
            pattern,
            view,
        })
    }

    fn row(&self) -> Option<&StepRowRow> {
        self.pattern.row(self.view.row)
    }

    /// The `n`th step of `row` that starts in the bar shown, from 1.
    fn step_of_bar(&self, row: &StepRowRow, n: usize) -> Result<u32, ControlError> {
        let bar = self.pattern.bar(self.view.bar);
        let mut cells = super::cells_of(&self.pattern, row, &bar);
        cells.retain(|c| c.whole_start >= bar.start);
        if let Some(c) = n.checked_sub(1).and_then(|i| cells.get(i)) {
            return Ok(c.step);
        }
        let name = &row.name;
        Err(unavailable(&match cells.len() {
            0 => format!("{name} has no step that starts in this bar"),
            1 => format!("{name} has only 1 step in this bar"),
            n => format!("{name} has only {n} steps in this bar"),
        }))
    }
}

/// Whether `id` can run from a menu or key now.
pub fn enabled(id: &str, d: &DocumentModel) -> bool {
    if pattern::is_hidden(id, d.has_pattern()) || pattern::needs_targets(id) {
        return false;
    }
    let free = !d.gesture_open();
    match id {
        GET => true,
        CREATE => free && create_track(d, keys_slot(d)).is_some(),
        FROM_NOTES => free && d.first_selected_midi_region().is_some(),
        _ => (free || is_view(id)) && Selected::of(d).is_some(),
    }
}

/// `id`'s check mark.
pub fn is_on(id: &str, d: &DocumentModel) -> bool {
    let Some(s) = Selected::of(d) else {
        return false;
    };
    match id {
        "pattern.show_repeats" => s.view.lower == LowerLane::Repeats,
        "pattern.mute_row" => s.row().is_some_and(|r| r.mute),
        _ => false,
    }
}

/// Runs `id` with the channel's `args`.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    if !crate::translated_commands::IDS.contains(&id) {
        return run_own(id, args, d);
    }
    let given = |name: &str| args.iter().any(|(n, _)| n == name);
    let selected = if given("region") || given("row") || matches!(id, CREATE | FROM_NOTES) {
        None
    } else {
        Selected::of(d)
    };
    let Some(s) = selected else {
        return run_named(id, args, d);
    };
    let takes_row = registry::find(id).is_some_and(|c| c.params.iter().any(|p| p.name == "row"));
    let mut all = vec![int("region", s.view.region)];
    if takes_row {
        all.push(int("row", s.view.row));
    }
    all.extend_from_slice(args);
    let ran = run_named(id, &all, d)?;
    let made = id == ADD_ROW;
    d.change_step_view(s.slot, |p, v| {
        if made && let Some(last) = p.rows.rows.last() {
            (v.row, v.step) = (last.id, 0);
        }
    });
    Ok(ran)
}

/// Runs `id` on what `args` name; Change Row says what it does to the
/// row beside what was asked.
fn run_named(
    id: &str,
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let named = |name: &str| number(id, args, name).ok().flatten();
    let changes = (id == SET_ROW).then(|| (named("region"), named("row")));
    let was = changes.and_then(|(region, row)| {
        let (region, row) = (region?, row?);
        Some((region, row, d.session().pattern(region).ok()??))
    });
    let mut done = crate::translated_commands::run(id, args, d)?;
    if let Some((region, row, was)) = was {
        say_row_change(d, region, row, &was);
        done.status = d.status().map(String::from);
    }
    Ok(done)
}

/// Says what a change of row `row` did beside what was asked: the hits
/// that went, and that the row begins elsewhere now. `was`: the pattern
/// before it.
fn say_row_change(d: &mut DocumentModel, region: u64, row: u64, was: &PatternRow) {
    let now = d.session().pattern(region).ok().flatten();
    let find = |p: &PatternRow| p.rows.iter().find(|r| r.id == row).cloned();
    let rows = find(was).zip(now.as_ref().and_then(find));
    let notes: Vec<String> = rows.map_or_else(Vec::new, |(mut old, new)| {
        old.name.clone_from(&new.name);
        let moves = moves(was.phase, &old, &new);
        loses(&old, new.steps.len())
            .into_iter()
            .chain(moves)
            .collect()
    });
    d.step_note((!notes.is_empty()).then(|| sentences(&notes)));
}

/// Runs `id` from a key or menu item, in editor window `window` or the
/// document window. What it needs comes from the Step Editor used last.
pub fn run_key(
    id: &str,
    d: &mut DocumentModel,
    window: Option<TornId>,
) -> Result<Ran, ControlError> {
    if let Some(w) = window {
        d.step_editor_used(DetailSlot::Window(w));
    }
    if pattern::needs_targets(id) {
        let title = registry::find(id).map_or(id, |c| c.title);
        return Err(unavailable(&format!(
            "{title} needs values that a key cannot give."
        )));
    }
    let args: Args = match id {
        GET => {
            match window {
                Some(w) => d.set_window_kind(w, DetailEditorKind::StepEditor),
                None => d.show_detail(DetailEditorKind::StepEditor),
            }
            return Ok(ran(d));
        }
        CREATE => {
            let from = window.map(DetailSlot::Window).or_else(|| keys_slot(d));
            return create_here(d, from);
        }
        FROM_NOTES => {
            let region = d.first_selected_midi_region().and_then(|b| b.region);
            vec![int("region", region.ok_or_else(|| unavailable(NO_REGION))?)]
        }
        "pattern.spread" => {
            let slot = d.step_command_slot();
            let frame = slot.and_then(|s| super::frame(d, s));
            let hits = frame.ok_or_else(|| unavailable(NO_EDITOR))?.bottom.hits;
            vec![int("hits", hits.into())]
        }
        "pattern.turn" => vec![int("by", 1)],
        _ => vec![],
    };
    if id != FROM_NOTES && Selected::of(d).is_none() {
        return Err(unavailable(NO_EDITOR));
    }
    run(id, &args, d).map_err(|mut e| {
        e.message = plain_refusal(&e.message);
        e
    })
}

fn int(name: &str, v: u64) -> (String, ArgValue) {
    (
        name.into(),
        ArgValue::Int(i64::try_from(v).unwrap_or(i64::MAX)),
    )
}

/// The detail editor that has the keys.
fn keys_slot(d: &DocumentModel) -> Option<DetailSlot> {
    match d.edit_pane() {
        EditPane::Detail(slot) => Some(slot),
        _ => None,
    }
}

/// The track Create Pattern puts one on: when it comes from Step Editor
/// `from`, and that offers one, its track; else the selected one.
fn create_track(d: &DocumentModel, from: Option<DetailSlot>) -> Option<(u64, u64)> {
    let offered = from
        .filter(|s| super::offer(d, *s).is_some())
        .and_then(|s| d.detail_in(s))
        .and_then(|x| Some((x.target.seq(), x.target.lane()?)));
    offered.or_else(|| Some((d.selected_seq()?, d.selected_lane()?)))
}

/// Create Pattern from a key, or from the button of Step Editor `from`:
/// over the time selected on the track, else [`NEW_BARS`] bars from the
/// playhead's; the new pattern opens.
fn create_here(d: &mut DocumentModel, from: Option<DetailSlot>) -> Result<Ran, ControlError> {
    let (seq, lane) = create_track(d, from).ok_or_else(|| unavailable(NO_TRACK))?;
    let selection = d.selection();
    let here = matches!(&selection.lanes[..], [l] if (l.seq, l.lane) == (seq, lane));
    let chosen = selection.time_range.filter(|_| here);
    let (start, end) = match chosen {
        Some(r) => (r.start.max(0), r.end),
        None => {
            let _ = d.poll_transport();
            let play = d.last_transport();
            let at = if play.seq == Some(seq) { play.tick } else { 0 };
            let meter = d.sequence_info(seq).map(|i| i.meter.as_slice());
            let bars = MeterBars::new(meter.unwrap_or_default());
            let first = bars.bar_at(at.max(0));
            (first.start, bars.bar(first.number + NEW_BARS).start)
        }
    };
    let offered = from.filter(|s| super::offer(d, *s).is_some());
    let slot = offered.or_else(|| d.step_command_slot());
    let before: Vec<u64> = d.lane_events(seq, lane).iter().map(|e| e.id).collect();
    let args = [
        int("track", lane),
        int("tick", start.unsigned_abs()),
        int("length", end.saturating_sub(start).max(1).unsigned_abs()),
    ];
    let ran = crate::translated_commands::run(CREATE, &args, d)?;
    let events = d.lane_events(seq, lane);
    let made = events
        .iter()
        .find(|e| e.pattern.is_some() && !before.contains(&e.id));
    if let Some(region) = made.map(|e| e.id) {
        let target = EditorTarget::Region { seq, lane, region };
        match slot {
            Some(DetailSlot::Window(w)) => d.set_window_target(w, target),
            _ => d.open_detail(target, Some(DetailEditorKind::StepEditor)),
        }
    }
    Ok(ran)
}

/// The button of [`super::offer`] in `slot`: the pattern goes on that
/// editor's track and opens there. Refused when it offers none (any
/// more). A refusal shows in the status line.
pub fn create_in(slot: DetailSlot, d: &mut DocumentModel) -> Result<Ran, ControlError> {
    let made = match super::offer(d, slot) {
        Some(_) => create_here(d, Some(slot)),
        None => Err(unavailable(NO_OFFER)),
    };
    made.map_err(|e| crate::commands::refused(d, e))
}

/// `pattern.select`: in the editor that shows the region, else opened in
/// the pane. Nothing opens for a row or step the pattern does not have.
fn select(args: &[(String, ArgValue)], d: &mut DocumentModel) -> Result<Ran, ControlError> {
    let step = number(SELECT, args, "step")?;
    let step = step.map(|s| u32::try_from(s.saturating_sub(1)).unwrap_or(u32::MAX));
    let row = number(SELECT, args, "row")?;
    let open = Selected::of(d);
    let region = number(SELECT, args, "region")?.or(open.as_ref().map(|s| s.view.region));
    let region = region.ok_or_else(|| unavailable(NO_EDITOR))?;
    let shows = |d: &DocumentModel, slot: &DetailSlot| {
        d.step_pattern(*slot).is_some_and(|p| p.region == region)
    };
    let slot = open
        .map(|s| s.slot)
        .into_iter()
        .chain(d.slot_states().into_keys())
        .find(|s| shows(d, s));
    let read = d.session().pattern_read(region);
    let read = read.map_err(|e| {
        let mut e = from_viz(&e);
        e.message = plain_refusal(&e.message);
        e
    })?;
    let selected = slot.and_then(|s| d.step_view(s)).map(|v| v.row);
    let id = row.or(selected);
    let found = match id {
        Some(id) => read.rows.iter().find(|r| r.id == id),
        None => read.rows.first(),
    };
    let Some(found) = found else {
        let id = id.unwrap_or_default();
        return Err(failed(format!("There is no row {id} in this pattern.")));
    };
    let steps = found.steps.split(' ').count();
    if step.is_some_and(|s| s as usize >= steps) {
        return Err(failed(format!("{} has only {steps} steps.", found.name)));
    }
    // Opened only, it starts at its first bar.
    let show = if row.is_some() || step.is_some() {
        Show::Next
    } else {
        Show::Stay
    };
    let row = found.id;
    let slot = slot.unwrap_or_else(|| {
        let target = EditorTarget::Region {
            seq: read.seq,
            lane: read.lane,
            region,
        };
        d.open_detail(target, Some(DetailEditorKind::StepEditor));
        DetailSlot::Pane
    });
    d.step_editor_used(slot);
    d.select_step(slot, Some(row), step, show);
    Ok(ran(d))
}

/// The text or whole number of a command that asks for one: without it,
/// its dialog.
fn asked<'a>(
    id: &str,
    args: &'a [(String, ArgValue)],
    name: &str,
) -> Result<&'a ArgValue, ControlError> {
    let title = registry::find(id).map_or(id, |c| c.title);
    let given = args.iter().find(|(n, _)| n == name).map(|(_, v)| v);
    given.ok_or_else(|| ControlError::dialog(title, &[name]))
}

/// The editor's own commands.
fn run_own(
    id: &str,
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    if id == SELECT {
        return select(args, d);
    }
    let mut s = Selected::of(d).ok_or_else(|| unavailable(NO_EDITOR))?;
    let row = &s.row().ok_or_else(|| unavailable(NO_EDITOR))?.clone();
    if is_view(id) {
        look(id, args, &s, row, d)?;
        return Ok(ran(d));
    }
    if d.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    if let "pattern.fewer_hits" | "pattern.more_hits" = id {
        let by = if id == "pattern.more_hits" { 1 } else { -1 };
        d.nudge_spread_hits(s.slot, by);
        return Ok(ran(d));
    }
    let pad = pattern::step_number(id);
    if let Some(n) = pad {
        s.view.step = s.step_of_bar(row, n)?;
    }
    let Some(edit) = edit_of(id, args, &s, row)? else {
        // At its limit: nothing to change, and nothing to undo.
        return Ok(ran(d));
    };
    let of_step = matches!(edit, PatternEdit::SetSteps { .. });
    if !d.plain_edit(EditCommand::Pattern { edit }) {
        return Err(failed(d.status().unwrap_or(REFUSED)));
    }
    say_row_change(d, s.view.region, row.id, &s.pattern.rows);
    if pad.is_some() {
        d.select_step(s.slot, None, Some(s.view.step), Show::Stay);
    } else if of_step {
        d.select_step(s.slot, None, None, Show::Next);
    }
    Ok(ran(d))
}

/// A row with other steps can start elsewhere in a pattern that was split
/// or trimmed at its start (`phase` is not 0): what to say of it.
fn moves(phase: i64, was: &StepRowRow, now: &StepRowRow) -> Option<String> {
    // The step the region starts with, from 0.
    let first = |r: &StepRowRow| {
        let size = StepSize::from(r.size).ticks();
        phase
            .div_euclid(size)
            .rem_euclid(r.steps.len().max(1) as i64)
    };
    (first(now) != first(was)).then(|| {
        let (name, step) = (&now.name, first(now) + 1);
        format!("This pattern was split or trimmed, so {name} now begins here with step {step}")
    })
}

/// Moves the selection or the bar shown.
fn look(
    id: &str,
    args: &[(String, ArgValue)],
    s: &Selected,
    row: &StepRowRow,
    d: &mut DocumentModel,
) -> Result<(), ControlError> {
    let rows = &s.pattern.rows.rows;
    let at = rows.iter().position(|r| r.id == row.id).unwrap_or(0);
    let steps = row.steps.len().max(1) as u32;
    let mut pick = |row: Option<u64>, step: Option<u32>| {
        d.select_step(s.slot, row, step, Show::Next);
    };
    match id {
        "pattern.next_row" => pick(rows.get(at + 1).map(|r| r.id), None),
        "pattern.previous_row" => pick(rows.get(at.saturating_sub(1)).map(|r| r.id), None),
        "pattern.next_step" => pick(None, Some((s.view.step + 1) % steps)),
        "pattern.previous_step" => {
            let step = (s.view.step + steps - 1) % steps;
            d.select_step(s.slot, None, Some(step), Show::Back);
        }
        "pattern.next_bar" => d.show_step_bar(s.slot, s.view.bar + 1),
        "pattern.previous_bar" => d.show_step_bar(s.slot, s.view.bar - 1),
        _ => {
            let on = on_flag(id, args)?.unwrap_or(s.view.lower == LowerLane::Velocity);
            d.change_step_view(s.slot, |_, v| {
                v.lower = if on {
                    LowerLane::Repeats
                } else {
                    LowerLane::Velocity
                };
            });
        }
    }
    Ok(())
}

/// The edit of `id` on the selected step or row; `None` at its limit.
fn edit_of(
    id: &str,
    args: &[(String, ArgValue)],
    s: &Selected,
    row: &StepRowRow,
) -> Result<Option<PatternEdit>, ControlError> {
    let region = s.view.region;
    if let "pattern.swing_up" | "pattern.swing_down" = id {
        let was = s.pattern.rows.swing;
        let swing = moved(was, id == "pattern.swing_up", 1, SWING);
        return Ok((swing != was).then_some(PatternEdit::SetSwing { region, swing }));
    }
    let step = s.view.step;
    let cell = row.steps.get(step as usize).copied();
    let cell = cell.ok_or_else(|| unavailable(NO_EDITOR))?;
    let set_step = |value: StepCell| {
        (value != cell).then(|| PatternEdit::SetSteps {
            region,
            row: row.id,
            steps: vec![StepValueRow { step, value }],
        })
    };
    let on = || {
        if cell.velocity > 0 {
            Ok(())
        } else {
            let name = step_name(row, step).replace(", off", "");
            Err(unavailable(&format!("{name} is off. Turn it on first.")))
        }
    };
    let mut change = RowChange::default();
    match id {
        _ if id == TOGGLE || pattern::step_number(id).is_some() => {
            return Ok(set_step(switched(cell, cell.velocity == 0)));
        }
        "pattern.velocity_up" | "pattern.velocity_down" => {
            on()?;
            let was = velocity7(cell.velocity);
            let now = moved(was, id == "pattern.velocity_up", VELOCITY_STEP, 1..=127);
            if now == was {
                return Ok(None);
            }
            return Ok(set_step(StepCell {
                velocity: u16::from(now) << 9,
                ..cell
            }));
        }
        "pattern.repeats_up" | "pattern.repeats_down" => {
            on()?;
            let up = id == "pattern.repeats_up";
            let repeats = moved(cell.repeats, up, 1, 1..=MAX_REPEATS);
            return Ok(set_step(StepCell { repeats, ..cell }));
        }
        "pattern.longer" | "pattern.shorter" => {
            let was = row.steps.len() as u8;
            let now = moved(was, id == "pattern.longer", 1, 1..=MAX_STEPS as u8);
            if now == was {
                return Ok(None);
            }
            change.steps = Some(now);
        }
        "pattern.next_size" => {
            let sizes = StepSize::ALL;
            let was = StepSize::from(row.size);
            let at = sizes.iter().position(|x| *x == was).unwrap_or(0);
            change.size = Some(sizes[(at + 1) % sizes.len()].into());
        }
        "pattern.mute_row" => change.mute = Some(!row.mute),
        "pattern.rename_row" => match asked(id, args, "name")? {
            ArgValue::Text(name) => change.name = Some(name.clone()),
            _ => return Err(ControlError::params(id, "`name` is text")),
        },
        "pattern.change_note" => change.note = Some(byte(id, args, "note", 0..=127)?),
        "pattern.hit_length" => change.hit_len = Some(byte(id, args, "percent", 1..=100)?),
        _ => {
            return Err(ControlError::new(
                core_control::ErrorCode::UnknownId,
                format!("There is no command {id}."),
            ));
        }
    }
    let same = change.name.as_ref().is_none_or(|n| *n == row.name)
        && change.note.is_none_or(|n| n == row.note)
        && change.hit_len.is_none_or(|n| n == row.hit_len)
        && change.steps.is_none()
        && change.size.is_none()
        && change.mute.is_none();
    Ok((!same).then(|| change.of(region, row.id)))
}

/// What changes of a row; `None` stays.
#[derive(Debug, Clone, Default)]
pub struct RowChange {
    pub name: Option<String>,
    pub note: Option<u8>,
    pub steps: Option<u8>,
    pub size: Option<vizdaw_ffi::pattern::StepSizeRow>,
    /// In percent of a step.
    pub hit_len: Option<u8>,
    pub mute: Option<bool>,
}

impl RowChange {
    fn of(self, region: u64, row: u64) -> PatternEdit {
        PatternEdit::SetRow {
            region,
            row,
            name: self.name,
            note: self.note,
            steps: self.steps,
            size: self.size,
            hit_len: self.hit_len,
            mute: self.mute,
        }
    }
}

impl DocumentModel {
    /// The region and row the commands act on now, the note in words.
    pub fn selected_step_row(&self) -> Option<(u64, StepRowRow, String)> {
        let s = Selected::of(self)?;
        let row = s.row()?.clone();
        let note = core_model::command::event::note_name(row.note);
        Some((s.view.region, row, note))
    }

    /// Changes row `row` of pattern `region`, selected or not (a dialog, or
    /// the row's own size menu). Whether it applied; a refusal is the
    /// status.
    pub fn change_step_row(&mut self, region: u64, row: u64, change: RowChange) -> bool {
        if self.gesture_open() {
            self.set_status(Some(GESTURE_OPEN.into()));
            return false;
        }
        let was = self.session().pattern(region).ok().flatten();
        let edit = change.of(region, row);
        let done = self.plain_edit(EditCommand::Pattern { edit });
        if let Some(was) = was.filter(|_| done) {
            say_row_change(self, region, row, &was);
        }
        done
    }
}

/// `v` moved up or down by `by`, stopping at the ends of `range`.
fn moved(v: u8, up: bool, by: u8, range: std::ops::RangeInclusive<u8>) -> u8 {
    let to = if up {
        v.saturating_add(by)
    } else {
        v.saturating_sub(by)
    };
    to.clamp(*range.start(), *range.end())
}

/// The number `name` that `id` asks for, in `range`.
fn byte(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
    range: std::ops::RangeInclusive<u8>,
) -> Result<u8, ControlError> {
    let ArgValue::Int(n) = asked(id, args, name)? else {
        return Err(ControlError::params(
            id,
            format!("`{name}` is a whole number"),
        ));
    };
    let n = u8::try_from(*n).ok().filter(|n| range.contains(n));
    n.ok_or_else(|| {
        let (low, high) = (range.start(), range.end());
        ControlError::params(id, format!("`{name}` is {low} to {high}"))
    })
}
