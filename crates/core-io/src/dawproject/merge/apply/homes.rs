//! MIDI regions for what the merge brings in (Task 20 follow-up).
//!
//! **Theirs' clip is the region.** A note or MIDI event of theirs that the
//! merge inserts at the top level, and that theirs plays in one of its
//! note clips (a MIDI region of theirs' import), goes in owned by a region
//! with that clip's window, so it plays as theirs plays it: never cut
//! short by a region of ours the drawing rule would have put it in. A
//! region of ours on the track with exactly that window (unlooped,
//! unmuted) takes it (`RegionCmd::Insert`, then `RegionCmd::Join` into
//! ours'); otherwise a new region is made with the clip's name. A looped
//! clip's events come in flattened as they play, so its region spans every
//! pass and plays once. A use's events go in by the pass they play in,
//! within the use's region there if any. Events in no clip (songs from
//! before regions), in a nested use, or in a later pass of a Fill loop
//! follow the drawing rule as before.
//!
//! **Emptied regions go.** A MIDI region of ours whose every event the
//! merge deleted is deleted with them, unless theirs has a region with its
//! window. A region already empty in ours stays.

use super::{Cx, run};
use crate::dawproject::record::EventAt;
use core_model::command::{Command, EventCmd, RegionCmd};
use core_model::document::Document;
use core_model::error::ModelError;
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::history::History;
use core_model::ids::{AnyId, EventId, LaneId, SeqId};
use core_model::midi_region::{owned, window};
use core_model::placement::region_refusal;
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};

/// The region an event of theirs goes in, in ours' frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Home {
    /// Theirs' clip: its top-level event (a region or a use), the region
    /// inside a use, and the use's pass. The events of one clip go in one
    /// region.
    key: (u64, u64, i64),
    pub(super) start: Tick,
    /// Every pass of a looped region.
    pub(super) length: Tick,
    name: Option<String>,
}

/// The window of theirs' clip that plays theirs' event `at` at tick `tick`
/// (theirs' frame), for a track shifted by `shift`; none when theirs plays
/// it in no clip (a loose event at the top level, or one in a nested use).
pub(super) fn theirs_home(cx: &Cx<'_>, at: &EventAt, tick: i64, shift: i64) -> Option<Home> {
    let doc = &cx.th.doc;
    let (e, _) = doc.event(EventId(at.event)).ok()?;
    let region = e.region.and_then(|r| doc.event(r).ok().map(|(x, _)| x));
    let (from, to, key, name) = if at.event == at.top {
        // A top-level region: every pass of its loop.
        let region = region?;
        let EventBody::MidiRegion {
            length,
            name,
            loop_count,
            ..
        } = &region.body
        else {
            return None;
        };
        let passes = match loop_count {
            LoopCount::Count(n) => i64::from(*n).max(1),
            LoopCount::Fill => 1,
        };
        let from = region.tick.0;
        let to = from.saturating_add(length.0.saturating_mul(passes));
        (from, to, (region.id.0, 0, 0), name.clone())
    } else {
        // A use: the pass it plays in, within its region there if any.
        let (u, _) = doc.event(EventId(at.top)).ok()?;
        let EventBody::Reference { seq, length, .. } = &u.body else {
            return None;
        };
        let (_, inner) = doc.event(EventId(at.event)).ok()?;
        if inner.seq != *seq {
            return None;
        }
        let len = match length {
            Some(l) => l.0,
            None => core_model::query::seq_length(doc, *seq).ok()?.0,
        };
        if len < 1 {
            return None;
        }
        let pass = tick.saturating_sub(u.tick.0).div_euclid(len);
        let pass_start = u.tick.0.saturating_add(pass.saturating_mul(len));
        let (mut from, mut to) = (pass_start, pass_start.saturating_add(len));
        let base = tick.saturating_sub(e.tick.0);
        let mut name = doc.sequence(*seq).ok().map(|s| s.name.clone());
        let mut inner_region = 0;
        if let Some(r) = region {
            let (rs, re) = window(r)?;
            from = from.max(base.saturating_add(rs.0));
            to = to.min(base.saturating_add(re.0));
            inner_region = r.id.0;
            if let EventBody::MidiRegion { name: Some(n), .. } = &r.body {
                name = Some(n.clone());
            }
        }
        (from, to, (u.id.0, inner_region, pass), name)
    };
    if to <= from || tick < from || tick >= to {
        return None;
    }
    Some(Home {
        key,
        start: cx.to_ours(from, shift),
        length: Tick(to - from),
        name,
    })
}

/// The windows of theirs track `t`'s MIDI regions (active take), in ours'
/// frame for a track shifted by `shift`.
pub(super) fn theirs_windows(cx: &Cx<'_>, t: usize, shift: i64) -> BTreeSet<(Tick, Tick)> {
    let Some(ti) = cx.th.identity.tracks.get(t) else {
        return BTreeSet::new();
    };
    let Ok(l) = cx.th.doc.lane(cx.th.seq, LaneId(ti.lane)) else {
        return BTreeSet::new();
    };
    l.active()
        .into_iter()
        .flat_map(|tk| tk.events.values())
        .filter_map(|e| match e.body {
            EventBody::MidiRegion { length, .. } => Some((cx.to_ours(e.tick.0, shift), length)),
            _ => None,
        })
        .collect()
}

/// The MIDI regions owning any of `events`.
pub(super) fn owners_of(doc: &Document, events: &BTreeSet<EventId>) -> BTreeSet<EventId> {
    events
        .iter()
        .filter_map(|e| doc.event(*e).ok().and_then(|(e, _)| e.region))
        .collect()
}

/// Those of `candidates` (regions that owned an event the merge deleted)
/// that now own nothing, hidden events included, and whose window theirs
/// has no region at (`keep`: start, length).
pub(super) fn emptied(
    doc: &Document,
    candidates: &BTreeSet<EventId>,
    keep: &BTreeSet<(Tick, Tick)>,
) -> Vec<EventId> {
    candidates
        .iter()
        .copied()
        .filter(|r| {
            let Ok((e, loc)) = doc.event(*r) else {
                return false;
            };
            let EventBody::MidiRegion { length, .. } = e.body else {
                return false;
            };
            if keep.contains(&(e.tick, length)) {
                return false;
            }
            doc.lane(loc.seq, loc.lane)
                .ok()
                .and_then(|l| l.take(loc.take))
                .is_some_and(|tk| owned(tk, *r).is_empty())
        })
        .collect()
}

/// A region of ours on `lane`'s active take with exactly `home`'s window
/// that a new region with it can join: no pattern (it never owns notes),
/// unlooped, unmuted, and no looped region starting inside the window
/// (Join's refusals).
fn reusable(doc: &Document, seq: SeqId, lane: LaneId, home: &Home) -> Option<EventId> {
    let tk = doc.lane(seq, lane).ok()?.active()?;
    let end = home.start.0.saturating_add(home.length.0);
    let looped_inside = tk.events.values().any(|e| {
        matches!(&e.body, EventBody::MidiRegion { loop_count, .. }
            if *loop_count != LoopCount::Count(1))
            && home.start.0 <= e.tick.0
            && e.tick.0 < end
    });
    if looped_inside {
        return None;
    }
    tk.events
        .values()
        .filter(|e| {
            !e.mute
                && e.pattern().is_none()
                && e.tick == home.start
                && matches!(&e.body, EventBody::MidiRegion { length, loop_count, .. }
                    if *length == home.length && *loop_count == LoopCount::Count(1))
        })
        .map(|e| e.id)
        .min()
}

/// Inserts `homed` into `lane`'s active take, each clip's events owned by
/// one region with its window ([`reusable`] one of ours, else a new one).
/// Returns the specs that cannot go in so (the track refuses a MIDI
/// region, or one lies outside its window): the caller inserts them by
/// the drawing rule.
pub(super) fn insert_homed(
    h: &mut History,
    seq: SeqId,
    lane: LaneId,
    homed: Vec<(EventSpec, Home)>,
) -> Result<Vec<EventSpec>, ModelError> {
    let mut groups: BTreeMap<(u64, u64, i64), (Home, Vec<EventSpec>)> = BTreeMap::new();
    for (spec, home) in homed {
        groups
            .entry(home.key)
            .or_insert_with(|| (home, Vec::new()))
            .1
            .push(spec);
    }
    let mut rest = Vec::new();
    for (_, (home, specs)) in groups {
        let body = EventBody::midi_region(home.length);
        if region_refusal(h.doc(), seq, lane, &body).is_some() {
            rest.extend(specs);
            continue;
        }
        let end = home.start.0.saturating_add(home.length.0);
        let (inside, outside): (Vec<EventSpec>, Vec<EventSpec>) = specs
            .into_iter()
            .partition(|s| home.start <= s.tick && s.tick.0 < end);
        rest.extend(outside);
        if inside.is_empty() {
            continue;
        }
        let ours = reusable(h.doc(), seq, lane, &home);
        let r = run(
            h,
            Command::Region(RegionCmd::Insert {
                seq,
                lane,
                tick: home.start,
                length: home.length,
                name: home.name.clone(),
                events: inside,
            }),
        )?;
        let made = r.created.iter().find_map(|id| match id {
            AnyId::Event(e) => Some(*e),
            _ => None,
        });
        if let (Some(ours), Some(made)) = (ours, made) {
            run(
                h,
                Command::Region(RegionCmd::Join {
                    regions: vec![ours, made],
                }),
            )?;
        }
    }
    Ok(rest)
}

/// Deletes `regions` (empty ones: nothing else goes with them).
pub(super) fn delete_regions(h: &mut History, regions: Vec<EventId>) -> Result<(), ModelError> {
    if regions.is_empty() {
        return Ok(());
    }
    run(h, Command::Event(EventCmd::Delete { events: regions }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_engine::fixtures::{BAR, Builder};
    use core_model::command::PatternCmd;

    /// A pattern never owns notes, so theirs' clip with its very window
    /// gets a region of its own.
    #[test]
    fn a_pattern_is_never_reused() {
        let mut b = Builder::new();
        let (seq, lane) = b.sequence("Song", "Beat", None).unwrap();
        let home = |tick| Home {
            key: (0, 0, 0),
            start: Tick(tick),
            length: Tick(BAR),
            name: None,
        };
        b.run(Command::Region(RegionCmd::Insert {
            seq,
            lane,
            tick: Tick(0),
            length: Tick(BAR),
            name: None,
            events: Vec::new(),
        }))
        .unwrap();
        b.run(Command::Pattern(PatternCmd::Create {
            seq,
            lane,
            tick: Tick(BAR),
            length: Tick(BAR),
            name: None,
        }))
        .unwrap();
        assert!(reusable(b.doc(), seq, lane, &home(0)).is_some());
        assert_eq!(reusable(b.doc(), seq, lane, &home(BAR)), None);
    }
}
