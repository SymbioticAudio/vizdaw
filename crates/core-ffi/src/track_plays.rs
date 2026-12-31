//! Where each track plays: its output path, and the destinations its
//! content reaches. The mixer hides the channels only hidden tracks play.

use core_model::document::Document;
use core_model::event::EventBody;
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
    /// The audio output paths it plays, in ID order: its own, and those of
    /// the tracks in the sequences it references.
    pub paths: Vec<u64>,
    /// The destinations it plays, in ID order: its own, those its drum
    /// rows and the events of its active take name for themselves, and
    /// those of the tracks in the sequences it references.
    pub dests: Vec<u64>,
}

/// Whether a track of `doc` is hidden.
pub(crate) fn any_hidden(doc: &Document) -> bool {
    doc.sequences()
        .values()
        .any(|s| s.lanes.iter().any(|l| l.hidden))
}

/// What one track plays by itself, and the sequences it references.
#[derive(Debug, Clone)]
struct Own {
    row: TrackPlaysRow,
    refs: Vec<u64>,
}

/// Every track's own part as last worked out, with the revision it was
/// worked out at: a track's events are gone through again only when it
/// changed. What its references play is added anew each time: a change
/// there does not change the track.
#[derive(Debug, Default)]
pub(crate) struct TrackPlays(BTreeMap<(SeqId, LaneId), (u64, Own)>);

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
                let own = kept.map_or_else(|| own(s.id, l), |(_, o)| o);
                out.push(own.clone());
                self.0.insert(key, (rev, own));
            }
        }
        with_references(out)
    }
}

/// Adds to each of `tracks` (every sequence's) what the sequences it
/// references play, and those they reference: all their tracks, hidden and
/// muted ones too. A sequence that is gone adds nothing, and one met again
/// (a circle) adds nothing more.
fn with_references(tracks: Vec<Own>) -> Vec<TrackPlaysRow> {
    let mut by_seq: BTreeMap<u64, Vec<&Own>> = BTreeMap::new();
    for t in &tracks {
        by_seq.entry(t.row.seq).or_default().push(t);
    }
    let whole = |t: &Own| {
        let mut row = t.row.clone();
        if t.refs.is_empty() {
            return row;
        }
        let mut paths: BTreeSet<u64> = row.paths.iter().copied().collect();
        let mut dests: BTreeSet<u64> = row.dests.iter().copied().collect();
        let (mut met, mut due) = (BTreeSet::new(), t.refs.clone());
        while let Some(seq) = due.pop() {
            if !met.insert(seq) {
                continue;
            }
            for x in by_seq.get(&seq).into_iter().flatten() {
                paths.extend(&x.row.paths);
                dests.extend(&x.row.dests);
                due.extend(&x.refs);
            }
        }
        row.paths = paths.into_iter().collect();
        row.dests = dests.into_iter().collect();
        row
    };
    tracks.iter().map(whole).collect()
}

fn own(seq: SeqId, lane: &Lane) -> Own {
    let events = lane.active().into_iter().flat_map(|t| t.events.values());
    let refs: BTreeSet<u64> = events
        .filter_map(|e| match e.body {
            EventBody::Reference { seq, .. } => Some(seq.0),
            _ => None,
        })
        .collect();
    Own {
        row: row(seq, lane),
        refs: refs.into_iter().collect(),
    }
}

fn row(seq: SeqId, lane: &Lane) -> TrackPlaysRow {
    TrackPlaysRow {
        seq: seq.0,
        lane: lane.id.0,
        hidden: lane.hidden,
        paths: lane.audio_out.iter().map(|p| p.0).collect(),
        dests: dests(lane).into_iter().map(|d| d.0).collect(),
    }
}

/// The destinations `lane` plays by itself. Its own counts when it has no output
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A track of sequence `seq` on destination `seq`, that references
    /// `refs`.
    fn track(seq: u64, refs: &[u64]) -> Own {
        Own {
            row: TrackPlaysRow {
                seq,
                lane: seq * 10,
                hidden: false,
                paths: vec![],
                dests: vec![seq],
            },
            refs: refs.to_vec(),
        }
    }

    /// The model refuses such references; the walk must end all the same.
    #[test]
    fn a_circle_ends_and_a_gone_sequence_adds_nothing() {
        let tracks = vec![track(1, &[2]), track(2, &[1, 9]), track(3, &[3])];
        let rows = with_references(tracks);
        let dests: Vec<&[u64]> = rows.iter().map(|r| &r.dests[..]).collect();
        assert_eq!(dests, [&[1, 2][..], &[1, 2], &[3]]);
    }
}
