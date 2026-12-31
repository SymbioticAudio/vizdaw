//! Where each track plays: its output path, and the destinations its
//! content reaches. The mixer hides the channels only hidden tracks play.

use core_model::document::Document;
use core_model::ids::{DestId, LaneId, SeqId};
use core_model::lane::Lane;
use std::collections::{BTreeMap, BTreeSet};

use crate::revs::Revisions;

/// Where one track plays.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TrackPlaysRow {
    /// Sequence ID.
    pub seq: u64,
    /// Lane ID.
    pub lane: u64,
    /// The track is hidden.
    pub hidden: bool,
    /// Its audio output path.
    pub path: Option<u64>,
    /// The destinations it plays, in ID order: its own, and those its
    /// drum rows and the events of its active take name for themselves.
    pub dests: Vec<u64>,
}

/// Whether a track of `doc` is hidden.
pub(crate) fn any_hidden(doc: &Document) -> bool {
    doc.sequences()
        .values()
        .any(|s| s.lanes.iter().any(|l| l.hidden))
}

/// Every track's row as last worked out, with the revision it was worked
/// out at: a track's events are gone through again only when it changed.
#[derive(Debug, Default)]
pub(crate) struct TrackPlays(BTreeMap<(SeqId, LaneId), (u64, TrackPlaysRow)>);

impl TrackPlays {
    /// Every track's row, by sequence ID, then in display order. `revs`
    /// are `doc`'s.
    pub fn rows(&mut self, doc: &Document, revs: &Revisions) -> Vec<TrackPlaysRow> {
        let mut last = std::mem::take(&mut self.0);
        let mut out = Vec::new();
        for s in doc.sequences().values() {
            for l in &s.lanes {
                let key = (s.id, l.id);
                let rev = revs.rev(s.id, l.id).unwrap_or(0);
                let kept = last.remove(&key).filter(|(at, _)| *at == rev);
                let row = kept.map_or_else(|| row(s.id, l), |(_, r)| r);
                out.push(row.clone());
                self.0.insert(key, (rev, row));
            }
        }
        out
    }
}

fn row(seq: SeqId, lane: &Lane) -> TrackPlaysRow {
    TrackPlaysRow {
        seq: seq.0,
        lane: lane.id.0,
        hidden: lane.hidden,
        path: lane.audio_out.map(|p| p.0),
        dests: dests(lane).into_iter().map(|d| d.0).collect(),
    }
}

/// The destinations `lane` plays. Its own counts when it has no output
/// path, else only while something on it goes there.
fn dests(lane: &Lane) -> BTreeSet<DestId> {
    let rows = lane.drum.iter().flat_map(|d| d.rows.iter());
    let mut out: BTreeSet<DestId> = rows.filter_map(|r| r.dest).collect();
    let mut own = lane.audio_out.is_none();
    let mut plays = |dest: Option<DestId>| match dest {
        Some(d) => {
            out.insert(d);
        }
        None => own = true,
    };
    for e in lane.active().into_iter().flat_map(|t| t.events.values()) {
        if e.body.is_midi() {
            plays(e.dest);
        }
        if let Some(p) = e.pattern() {
            p.rows.iter().for_each(|r| plays(r.dest));
        }
    }
    out.extend(lane.midi_dest.filter(|_| own));
    out
}
