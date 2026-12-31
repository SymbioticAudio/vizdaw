//! Select-and-modify.

use super::event::{rehome_changed, spans};
use super::{Context, Report};
use crate::document::Document;
use crate::error::Result;
use crate::event::EventBody;
use crate::ids::{AnyId, EventId, LaneId, SeqId};
use crate::midi_region::{cut_length, expand_regions, is_hidden, rehome, set_length, window};
use crate::modify::{Modify, apply_modify};
use crate::rule::{Rule, SelectMode, events_matching, filter_events};
use crate::selection::Selection;
use crate::time::Tick;
use im::OrdSet;
use std::collections::{BTreeMap, BTreeSet};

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
            return Err(crate::error::ModelError::invalid(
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
        // Nor does it change a hidden event a rule found (the composer did
        // not pick it): moved, it would come back.
        targets = expand_regions(d, &targets, !delete);
        if !delete {
            targets.retain(|id| {
                !regions.contains(id)
                    && (rule.is_none() || base.events.contains(id) || !is_hidden(d, *id))
            });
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
        let before = spans(d, &targets)?;
        // The notes their region's end cuts, with the length they are heard.
        let cut: Vec<(EventId, Tick)> = targets
            .iter()
            .filter_map(|id| Some((*id, cut_length(d, *id)?)))
            .collect();
        let made = r.created.len();
        targets = match m {
            // A tempo line changes no event: the selection stays what it
            // was, not every event under the line (final review Minor 2).
            Modify::Line(c) if c.target == crate::strip::LineTarget::Tempo => {
                crate::strip::apply_line(d, &base.lanes, &targets, c, r)?;
                base.events.iter().copied().collect()
            }
            // A line draws into the selection's lanes (Plan 4d Ruling 16).
            Modify::Line(c) => crate::strip::apply_line(d, &base.lanes, &targets, c, r)?,
            _ => apply_modify(d, &targets, m, r)?,
        };
        // A cut note the modify moved, its length left alone, keeps the cut.
        let was: BTreeMap<EventId, (Tick, Option<Tick>)> =
            before.iter().map(|(id, t, n)| (*id, (*t, *n))).collect();
        for (id, heard) in cut {
            let now = spans(d, &[id]).ok().and_then(|s| s.first().copied());
            if let (Some((_, tick, length)), Some((from, stored))) = (now, was.get(&id))
                && tick != *from
                && length == *stored
            {
                set_length(d, id, heard)?;
            }
        }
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
                    .filter(|e| !is_hidden(d, e.id))
                    .map(|e| e.id)
                    .collect()
            })
            .unwrap_or_default();
        if notes.is_empty() {
            return Err(crate::error::ModelError::invalid(format!(
                "Track {} has no notes there.",
                lane.0
            )));
        }
        sel.lanes.insert((seq, *lane));
        sel.events.extend(notes);
    }
    Ok(sel)
}
