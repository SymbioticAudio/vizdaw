//! Co-Producer's pattern edits (step sequencer plan Task 7). Each names the
//! pattern by its region, and a row by region and row together: a row's ID
//! is unique in its pattern only. Also what a command that edits a range
//! of notes says where it meets a pattern, which keeps its hits.

use super::args::{model, need_id, need_int, need_text, opt_flag, opt_int, opt_text};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use crate::pattern::steps_of;
use core_control::pattern::parse_steps;
use core_control::registry::ArgValue;
use core_editor::drum::{followed_name, next_row, row_name};
use core_model::command::pattern::{NO_ROW, NOT_A_PATTERN, PatternCmd, RowChange};
use core_model::command::{Command, event::PATTERNS_LEFT};
use core_model::document::Document;
use core_model::event::{Event, EventBody};
use core_model::ids::{EventId, LaneId, SeqId, StepRowId};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::query::loop_ghosts;
use core_model::time::Tick;

type Args = [(String, ArgValue)];

/// The refusal of a note edit over a range with only a pattern.
pub const IT_IS_A_PATTERN: &str =
    "This is a pattern. Use pattern.set_steps, or pattern.to_notes first.";

/// The pattern `region` names.
fn pattern<'a>(
    doc: &'a Document,
    id: &str,
    args: &Args,
) -> Result<(EventId, &'a StepPattern), VizError> {
    let region = EventId(need_id(id, args, "region")?);
    let (e, _) = doc
        .event(region)
        .map_err(|_| model(format!("{id}: `region` names no region")))?;
    let p = e.pattern().ok_or_else(|| model(NOT_A_PATTERN))?;
    Ok((region, p))
}

/// The row `region` and `row` name, and its place.
fn row<'a>(
    doc: &'a Document,
    id: &str,
    args: &Args,
) -> Result<(EventId, usize, &'a StepRow, &'a StepPattern), VizError> {
    let (region, p) = pattern(doc, id, args)?;
    let row = StepRowId(need_id(id, args, "row")?);
    let mut rows = p.rows.iter().enumerate();
    let (i, r) = rows
        .find(|(_, r)| r.id == row)
        .ok_or_else(|| model(NO_ROW))?;
    Ok((region, i, r, p))
}

/// A whole number that fits `T`, if given.
fn small<T: TryFrom<i64>>(id: &str, args: &Args, name: &str) -> Result<Option<T>, VizError> {
    let fit = |v| T::try_from(v).map_err(|_| model(format!("{id}: `{name}` is out of range")));
    opt_int(id, args, name)?.map(fit).transpose()
}

/// A name, if given.
fn name(id: &str, args: &Args) -> Result<Option<String>, VizError> {
    let valid = |t| {
        core_model::lane::valid_name(t)
            .map(str::to_owned)
            .ok_or_else(|| {
                model(format!(
                    "{id}: `name` cannot be empty or hold control or zero-width characters"
                ))
            })
    };
    opt_text(id, args, "name")?.map(valid).transpose()
}

fn one(cmd: PatternCmd) -> Vec<Command> {
    vec![Command::Pattern(cmd)]
}

/// `pattern.set_steps`: the steps that differ, so the others keep their
/// exact velocities.
pub(crate) fn set_steps(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (region, _, r, _) = row(doc, id, args)?;
    let new = parse_steps(need_text(id, args, "steps")?)
        .map_err(|m| model(format!("{id}: `steps`: {m}")))?;
    if new.len() != r.steps.len() {
        return Err(model(format!(
            "{id}: `steps` has {} entries and this row {} steps: give one for each (pattern.set_row changes how many)",
            new.len(),
            r.steps.len()
        )));
    }
    let mut steps = Vec::new();
    for (i, (new, old)) in new.into_iter().zip(steps_of(r)).enumerate() {
        // A step that is off has no repeats to keep.
        if new == old || (new.0 == 0 && old.0 == 0) {
            continue;
        }
        let kept = r.steps.get(i).filter(|_| new.0 == old.0);
        let step = Step {
            velocity: kept.map_or(u16::from(new.0) << 9, |s| s.velocity),
            repeats: new.1,
        };
        steps.push((u8::try_from(i).unwrap_or(u8::MAX), step));
    }
    if steps.is_empty() {
        return Ok(vec![]);
    }
    let row = r.id;
    Ok(one(PatternCmd::SetSteps { region, row, steps }))
}

/// `pattern.set_row`. A name that only said the old note follows the new.
pub(crate) fn set_row(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (region, _, r, _) = row(doc, id, args)?;
    let note = small::<u8>(id, args, "note")?;
    let size = opt_text(id, args, "size")?
        .map(|t| {
            let mut all = StepSize::ALL.into_iter();
            all.find(|s| s.label() == t)
                .ok_or_else(|| model(format!("{id}: `size` is not one of the step sizes")))
        })
        .transpose()?;
    let followed = || followed_name(&r.name, r.note, note?);
    let change = RowChange {
        name: name(id, args)?.or_else(followed),
        note,
        steps: small(id, args, "steps")?,
        size,
        hit_len: small(id, args, "hit_length")?,
        mute: opt_flag(id, args, "mute")?,
    };
    let row = r.id;
    Ok(one(PatternCmd::SetRow {
        region,
        row,
        change,
    }))
}

/// `pattern.add_row`: without a note the next free drum note.
pub(crate) fn add_row(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (region, p) = pattern(doc, id, args)?;
    let (note, called) = match small::<u8>(id, args, "note")? {
        Some(note) => (note, row_name(note)),
        None => {
            let used: Vec<u8> = p.rows.iter().map(|r| r.note).collect();
            next_row(&used).ok_or_else(|| model(format!("{id}: every note has a row")))?
        }
    };
    let name = name(id, args)?.unwrap_or(called);
    Ok(one(PatternCmd::AddRow { region, note, name }))
}

/// `pattern.remove_row`, `pattern.row_up`, `pattern.row_down`,
/// `pattern.spread` and `pattern.turn`.
pub(crate) fn edit_row(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (region, i, r, p) = row(doc, id, args)?;
    let row = r.id;
    Ok(match id {
        "pattern.remove_row" => one(PatternCmd::RemoveRow { region, row }),
        "pattern.row_up" => match i.checked_sub(1) {
            Some(to) => one(PatternCmd::MoveRow { region, row, to }),
            None => vec![],
        },
        "pattern.row_down" if i + 1 < p.rows.len() => {
            let to = i + 1;
            one(PatternCmd::MoveRow { region, row, to })
        }
        "pattern.row_down" => vec![],
        "pattern.spread" => {
            let hits = small(id, args, "hits")?;
            let hits = hits.ok_or_else(|| model(format!("{id}: give `hits`")))?;
            one(PatternCmd::Spread { region, row, hits })
        }
        "pattern.turn" => {
            let by = i32::try_from(need_int(id, args, "by")?)
                .map_err(|_| model(format!("{id}: `by` is out of range")))?;
            one(PatternCmd::Turn { region, row, by })
        }
        _ => return Err(model(format!("{id} does not edit a row"))),
    })
}

/// `pattern.set_swing`.
pub(crate) fn set_swing(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (region, _) = pattern(doc, id, args)?;
    let swing = small(id, args, "swing")?;
    let swing = swing.ok_or_else(|| model(format!("{id}: give `swing`")))?;
    Ok(one(PatternCmd::SetSwing { region, swing }))
}

/// `pattern.to_notes`.
pub(crate) fn to_notes(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (region, _) = pattern(doc, id, args)?;
    let regions = vec![region];
    Ok(one(PatternCmd::ToNotes { regions }))
}

/// `pattern.from_notes`; the core says what cannot become a pattern.
pub(crate) fn from_notes(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let region = EventId(need_id(id, args, "region")?);
    doc.event(region)
        .map_err(|_| model(format!("{id}: `region` names no region")))?;
    Ok(one(PatternCmd::FromNotes { region }))
}

/// `pattern.create`: a region with an empty pattern on a MIDI or
/// instrument track.
pub(crate) fn create(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let lane = LaneId(need_id(id, args, "track")?);
    let mut seqs = doc.sequences().values();
    let seq = seqs
        .find(|s| s.lane(lane).is_some())
        .ok_or_else(|| model(format!("{id}: `track` names no track")))?
        .id;
    if crate::tracks::track_kind(doc, seq, lane)? == crate::tracks::TrackKindRow::Audio {
        return Err(model(format!(
            "{id}: `track` must be a MIDI or instrument track"
        )));
    }
    let ticks = |name: &str, min: i64| {
        let v = need_int(id, args, name)?;
        (min..=core_model::rules::MAX_TICKS)
            .contains(&v)
            .then_some(Tick(v))
            .ok_or_else(|| model(format!("{id}: `{name}` is outside the timeline")))
    };
    Ok(one(PatternCmd::Create {
        seq,
        lane,
        tick: ticks("tick", 0)?,
        length: ticks("length", 1)?,
        name: name(id, args)?,
    }))
}

/// The spans pattern region `e` of `length` plays in: its own, then each
/// repeat of its loop.
pub(crate) fn passes(doc: &Document, e: &Event, length: Tick) -> Vec<(Tick, Tick)> {
    let mut out = vec![(e.tick, e.tick + length)];
    out.extend(loop_ghosts(doc, e.id).unwrap_or_default());
    out
}

/// Whether pattern region `e` plays a hit of `pitches` (`None`: of any)
/// that starts in `range` (`None`: anywhere), a muted one too, in any pass
/// of its loop.
fn plays_in(
    doc: &Document,
    e: &Event,
    range: Option<(Tick, Tick)>,
    pitches: Option<&[u8]>,
) -> bool {
    let hits = crate::pattern::region_hits(e);
    let mut hits = hits
        .iter()
        .filter(|h| pitches.is_none_or(|ps| ps.contains(&h.pitch)))
        .map(|h| h.tick - e.tick.0)
        .peekable();
    let Some((start, end)) = range else {
        return hits.peek().is_some();
    };
    if hits.peek().is_none() {
        return false;
    }
    let hits: Vec<i64> = hits.collect();
    let EventBody::MidiRegion { length, .. } = &e.body else {
        return false;
    };
    passes(doc, e, *length)
        .into_iter()
        // A pass outside the range has no hit in it.
        .filter(|(from, to)| *from < end && *to > start)
        .any(|(from, to)| {
            let mut at = hits.iter().map(|h| Tick(from.0 + h));
            at.any(|t| t < to && t >= start && t < end)
        })
}

/// Whether the active take of `lane` has a pattern that plays in `range`.
pub(crate) fn meets(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
    range: Option<(Tick, Tick)>,
    pitches: Option<&[u8]>,
) -> bool {
    let take = doc.lane(seq, lane).ok().and_then(|l| l.active());
    let mut events = take.into_iter().flat_map(|t| t.events.values());
    events.any(|e| e.pattern().is_some() && plays_in(doc, e, range, pitches))
}

/// What note command `id` with `args` says when a pattern plays where it
/// changes notes: the pattern stays as it is.
pub(crate) fn left(doc: &Document, id: &str, args: &Args) -> Option<&'static str> {
    let met = match id {
        "midi.delete_notes" | "midi.move_notes" | "midi.set_notes" => {
            super::midi::meets_pattern(doc, id, args)
        }
        _ if id.starts_with("modify.") && id.ends_with("_notes") => {
            crate::chores::meets_pattern(doc, id, args)
        }
        _ => return None,
    };
    matches!(met, Ok(true)).then_some(PATTERNS_LEFT)
}
