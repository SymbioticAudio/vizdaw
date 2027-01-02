//! Select-and-modify.

use super::event::{PATTERNS_LEFT, rehome_changed, spans};
use super::{Context, Report};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{EventBody, EventSpec};
use crate::ids::{AnyId, EventId, LaneId, SeqId};
use crate::midi_region::{Hearing, expand_regions, hear, rehome, window};
use crate::modify::{Modify, apply_modify};
use crate::rule::{Rule, SelectMode, events_matching, filter_events};
use crate::selection::Selection;
use crate::strip::LineTarget;
use crate::time::Tick;
use im::OrdSet;
use std::collections::BTreeSet;

/// Runs a select-and-modify and returns the new selection.
pub(crate) fn apply(
    d: &mut Document,
    ctx: Context<'_>,
    rule: Option<&Rule>,
    mode: SelectMode,
    modify: Option<&Modify>,
    to_copy: bool,
    r: &mut Report,
) -> Result<Selection> {
    let base = ctx.selection.retain_existing(d);
    let hidden = &ctx.filter.hidden_lanes;
    // The selection as chosen, regions too, less what the view hides (a
    // rule would drop the regions).
    let visible: OrdSet<EventId> = base
        .events
        .iter()
        .copied()
        .filter(|id| {
            d.event(*id)
                .is_ok_and(|(e, loc)| ctx.filter.allows(loc.lane, e.body.kind()))
        })
        .collect();
    let chosen: OrdSet<EventId> = match rule {
        None => visible,
        Some(rule) => match mode {
            SelectMode::Select => events_matching(d, &base.lanes, rule, ctx.filter)
                .into_iter()
                .collect(),
            SelectMode::Add => visible.union(
                events_matching(d, &base.lanes, rule, ctx.filter)
                    .into_iter()
                    .collect(),
            ),
            SelectMode::Refine => filter_events(d, visible.iter().copied(), rule, ctx.filter)
                .into_iter()
                .collect(),
        },
    };
    let mut targets: Vec<EventId> = chosen.iter().copied().collect();
    // The MIDI regions chosen (by hand: a rule never chooses one).
    let regions: BTreeSet<EventId> = targets
        .iter()
        .copied()
        .filter(|id| d.event(*id).is_ok_and(|(e, _)| window(e).is_some()))
        .collect();
    if let Some(m) = modify {
        if to_copy && matches!(m, Modify::Line(_)) {
            return Err(ModelError::invalid(
                "a Strip Chart line cannot change copies",
            ));
        }
        // Deleting copies would leave the document as it was.
        if to_copy && matches!(m, Modify::Delete) {
            return Ok(Selection {
                time_range: base.time_range,
                lanes: base.lanes,
                events: targets.into_iter().collect(),
            });
        }
        // A chosen region stands for its owned events: Delete takes them
        // all with it, hidden ones too; every other modify changes its
        // audible ones and leaves the region itself alone.
        let delete = matches!(m, Modify::Delete);
        if !delete {
            let is_pattern = |id: &EventId| d.event(*id).is_ok_and(|(e, _)| e.pattern().is_some());
            let only = targets.iter().all(is_pattern);
            match would_change_patterns(d, &base, hidden, &targets, m) {
                Ok(false) => {}
                Ok(true) if only => return Err(ModelError::invalid(PATTERNS_LEFT)),
                // Not a change their notes could take: nothing else is
                // chosen, so its own refusal is the answer.
                Err(e) if only => return Err(e),
                _ => r.warnings.push(PATTERNS_LEFT.to_string()),
            }
        }
        // An event its region hides is not there for them.
        targets = expand_regions(d, &targets, !delete);
        if !delete {
            targets.retain(|id| !regions.contains(id));
            let picked = !targets.is_empty() && rule.is_none();
            let mut hearing = Hearing::new(d);
            targets.retain(|id| !hearing.of(*id).hidden);
            if picked && targets.is_empty() && !matches!(m, Modify::Line(_)) {
                return Err(crate::error::ModelError::invalid(super::NOTES_HIDDEN));
            }
        }
        if to_copy {
            let mut copies = Vec::with_capacity(targets.len());
            for id in &targets {
                let (ev, loc) = d.event(*id)?;
                let owner = ev.region;
                let spec = ev.spec();
                let new_id = d.counters_mut().alloc_event();
                // A copy beside its source shares its region.
                let mut copy = spec.with_id(new_id);
                copy.region = owner;
                d.insert_event(loc.seq, loc.lane, Some(loc.take), copy)?;
                r.created.push(AnyId::Event(new_id));
                copies.push(new_id);
            }
            targets = copies;
        }
        // A change of starts or lengths works from the notes as heard.
        if matches!(
            m,
            Modify::Quantize(_)
                | Modify::Duration(_)
                | Modify::Legato
                | Modify::ScaleTime { .. }
                | Modify::Move { .. }
                | Modify::TrimStart { .. }
                | Modify::Change { .. }
                | Modify::Humanize { .. }
        ) {
            hear(d, &targets)?;
        }
        let before = spans(d, &targets)?;
        let made = r.created.len();
        targets = run_modify(d, &base, hidden, &targets, m, r)?;
        // The ownership rule: moved or lengthened events, and events the
        // modify made, find their region.
        rehome_changed(d, &before, r)?;
        let new: Vec<EventId> = r
            .created
            .get(made..)
            .unwrap_or_default()
            .iter()
            .filter_map(|id| match id {
                AnyId::Event(e) if d.event(*e).is_ok_and(|(x, _)| x.region.is_none()) => Some(*e),
                _ => None,
            })
            .collect();
        rehome(d, &new, r)?;
    }
    // Regions the modify left in place stay selected (copies are new
    // events, so a to-copy selection is the copies alone).
    if !to_copy {
        let kept: BTreeSet<EventId> = targets.iter().copied().collect();
        for id in regions {
            if d.event(id).is_ok() && !kept.contains(&id) {
                targets.push(id);
            }
        }
    }
    Ok(Selection {
        time_range: base.time_range,
        lanes: base.lanes,
        events: targets.into_iter().collect(),
    })
}

/// Runs `m` on `targets` and gives the events selected after it.
fn run_modify(
    d: &mut Document,
    base: &Selection,
    hidden: &OrdSet<LaneId>,
    targets: &[EventId],
    m: &Modify,
    r: &mut Report,
) -> Result<Vec<EventId>> {
    match m {
        // A tempo line changes no event: the selection stays what it
        // was, not every event under the line (final review Minor 2).
        Modify::Line(c) if c.target == LineTarget::Tempo => {
            crate::strip::apply_line(d, &base.lanes, targets, c, r)?;
            Ok(base.events.iter().copied().collect())
        }
        // A line draws into the selection's lanes (Plan 4d Ruling 16),
        // less those the view hides.
        Modify::Line(c) => {
            let shown = base.lanes.iter().copied();
            let lanes = shown.filter(|(_, l)| !hidden.contains(l)).collect();
            crate::strip::apply_line(d, &lanes, targets, c, r)
        }
        _ => apply_modify(d, targets, m, r),
    }
}

/// Whether `m` on `chosen` would change the notes of a pattern among them,
/// were they stored: tried on a copy where they are.
fn would_change_patterns(
    d: &Document,
    base: &Selection,
    hidden: &OrdSet<LaneId>,
    chosen: &[EventId],
    m: &Modify,
) -> Result<bool> {
    // The other lines change a tempo or controllers, never a note.
    if matches!(m, Modify::Line(c) if !matches!(c.target, LineTarget::Value(_))) {
        return Ok(false);
    }
    let mut trial = d.clone();
    let mut notes = Vec::new();
    for id in chosen {
        let (e, loc) = d.event(*id)?;
        let (Some(p), Some((start, end))) = (e.pattern(), window(e)) else {
            continue;
        };
        let mut region = e.clone();
        if let EventBody::MidiRegion { pattern, .. } = &mut region.body {
            *pattern = None;
        }
        trial.replace_event(region)?;
        for h in p.hits(end - start) {
            let Some(row) = p.rows.get(h.row) else {
                continue;
            };
            let body = EventBody::note(row.note, h.velocity, h.length);
            let mut spec = EventSpec::new(start + h.at, body);
            spec.dest = row.dest;
            let mut note = spec.with_id(trial.counters_mut().alloc_event());
            note.region = Some(*id);
            notes.push(note.clone());
            trial.insert_event(loc.seq, loc.lane, Some(loc.take), note)?;
        }
    }
    if notes.is_empty() {
        return Ok(false);
    }
    let mut targets = expand_regions(&trial, chosen, true);
    {
        // As for the edit itself: a hidden note takes no part.
        let mut hearing = Hearing::new(&trial);
        targets.retain(|id| trial.event(*id).is_ok_and(|(e, _)| window(e).is_none()));
        targets.retain(|id| !hearing.of(*id).hidden);
    }
    run_modify(
        &mut trial,
        base,
        hidden,
        &targets,
        m,
        &mut Report::default(),
    )?;
    Ok(notes
        .iter()
        .any(|n| !trial.event(n.id).is_ok_and(|(e, _)| e == n)))
}

/// A selection of the notes of `lanes`' active takes in `seq` that start
/// in `range` (`[start, end)`; `None`: all of them) and that no region
/// hides, for a `ModifyNotes` (plan 8c Ruling 2). `Invalid` "Track <id>
/// has no notes there." for the first lane that is not in `seq` or has no
/// such note.
pub(crate) fn notes_of(
    d: &Document,
    seq: SeqId,
    lanes: &[LaneId],
    range: Option<(Tick, Tick)>,
) -> Result<Selection> {
    let mut sel = Selection::default();
    let mut hearing = Hearing::new(d);
    for lane in lanes {
        let notes: Vec<EventId> = d
            .sequence(seq)
            .ok()
            .and_then(|s| s.lane(*lane))
            .and_then(|l| l.active())
            .map(|t| {
                t.events
                    .values()
                    .filter(|e| matches!(e.body, EventBody::Note { .. }))
                    .filter(|e| range.is_none_or(|(a, b)| e.tick >= a && e.tick < b))
                    .filter(|e| !hearing.heard(e, (seq, *lane, t.id)).hidden)
                    .map(|e| e.id)
                    .collect()
            })
            .unwrap_or_default();
        if notes.is_empty() {
            return Err(ModelError::invalid(format!(
                "Track {} has no notes there.",
                lane.0
            )));
        }
        sel.lanes.insert((seq, *lane));
        sel.events.extend(notes);
    }
    Ok(sel)
}
