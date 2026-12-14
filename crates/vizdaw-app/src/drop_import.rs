//! Files dropped on the arrangement (Swift `AudioDrop`, and the drop part
//! of `InterchangeModel`): where a drop lands, which dropped paths are
//! files, and the queue the MIDI files wait in. The core takes one MIDI
//! import at a time, so the files queue: the next starts when the one
//! before ends, and one that fails is reported and the queue moves on.

use std::collections::VecDeque;
use std::path::PathBuf;

use vizdaw_ffi::events::{EventKindRow, MeterEntryRow};
use vizdaw_ffi::{ImportTargetRow, JobKindRow, MidiImportRequestRow};

use crate::document::DocumentModel;
use crate::editor::Snap;
use crate::for_daw::BLOCKING;

/// The drop tick: snapped when snap is on, never before 0.
pub fn drop_tick(tick: i64, snap: &Snap, meter: &[MeterEntryRow]) -> i64 {
    snap.apply(tick, meter).max(0)
}

/// Where files dropped on row `row` (`None`: below the tracks) at `tick`
/// go: that row's track, else new tracks; `None` without a sequence.
pub fn drop_target(
    seq: Option<u64>,
    lanes: &[u64],
    row: Option<usize>,
    tick: i64,
    snap: &Snap,
    meter: &[MeterEntryRow],
) -> Option<ImportTargetRow> {
    let seq = seq?;
    let lane = row.and_then(|r| lanes.get(r).copied());
    Some(ImportTargetRow {
        seq,
        lane,
        tick: drop_tick(tick, snap, meter),
    })
}

/// The files (not folders, not web addresses) among the dropped paths,
/// in order. A path that is not valid UTF-8 cannot go to the core and is
/// left out.
pub fn dropped_files(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter(|p| p.is_file())
        .filter_map(|p| p.to_str().map(str::to_owned))
        .collect()
}

/// Whether Open and drops send `path` to the MIDI import (any case).
pub fn is_midi(path: &str) -> bool {
    crate::store::is_midi(std::path::Path::new(path))
}

/// The import of a dropped MIDI file: the defaults, at `t`.
pub fn drop_request(path: &str, t: &ImportTargetRow) -> MidiImportRequestRow {
    MidiImportRequestRow {
        path: path.to_owned(),
        new_project: false,
        seq: t.seq,
        lane: t.lane,
        tick: t.tick,
        channel_map: vec![],
        split_channels: None,
        mpe: false,
        use_tempo: false,
    }
}

/// The dropped MIDI files waiting for the running one.
#[derive(Default)]
pub struct DropQueue {
    waiting: VecDeque<MidiImportRequestRow>,
    /// The running dropped file's job.
    job: Option<u64>,
    /// `start_job` polls, which comes back to `start_next_drop`.
    starting: bool,
}

impl DocumentModel {
    /// Files dropped on a track list or the arrangement: every MIDI file
    /// imports with the defaults at `target`, each its own track(s) and
    /// undo step; the rest are audio.
    pub fn import_dropped(&mut self, paths: Vec<String>, target: ImportTargetRow) {
        self.import_dropped_to(paths, target, target);
    }

    /// [`import_dropped`](Self::import_dropped) onto a track that is only
    /// selected, not aimed at: MIDI files go there only when it takes
    /// MIDI, audio files only when it takes audio, else on new tracks
    /// (slice s88 Task 14a).
    pub fn import_dropped_on_selected(&mut self, paths: Vec<String>, target: ImportTargetRow) {
        let midi = self.selected_takes(target, EventKindRow::Note);
        let audio = self.selected_takes(target, EventKindRow::AudioRegion);
        self.import_dropped_to(paths, midi, audio);
    }

    fn import_dropped_to(
        &mut self,
        paths: Vec<String>,
        midi_target: ImportTargetRow,
        audio_target: ImportTargetRow,
    ) {
        let (midi, audio): (Vec<String>, Vec<String>) = paths.into_iter().partition(|p| is_midi(p));
        self.drops
            .waiting
            .extend(midi.iter().map(|p| drop_request(p, &midi_target)));
        if self.drops.job.is_none() {
            self.start_next_drop();
        }
        if !audio.is_empty() {
            self.import_audio_at(audio, Some(audio_target));
        }
    }

    /// Files dropped on the arrangement's display row `row` (`None`: below the
    /// tracks) at `tick`. False when there is nothing to drop or no
    /// sequence to drop it in.
    pub fn drop_on_arrangement(
        &mut self,
        paths: Vec<String>,
        row: Option<usize>,
        tick: i64,
    ) -> bool {
        if paths.is_empty() {
            return false;
        }
        let seq = self.selected_seq();
        // Each display row's track: a drop on an automation lane goes to
        // the track the lane belongs to.
        let lanes: Vec<u64> = self.arrange_rows().iter().map(|r| r.lane()).collect();
        let meter = seq
            .and_then(|s| self.sequence_info(s))
            .map(|i| i.meter.clone())
            .unwrap_or_default();
        let Some(target) = drop_target(seq, &lanes, row, tick, &self.layout().snap, &meter) else {
            return false;
        };
        self.import_dropped(paths, target);
        true
    }

    /// How many dropped MIDI files wait for a job to end.
    pub fn drops_waiting(&self) -> usize {
        self.drops.waiting.len()
    }

    /// Starts the queue's next file; one refused at the start, or ended on
    /// `start_job`'s own poll, lets the one after it go at once.
    pub(crate) fn start_next_drop(&mut self) {
        if self.drops.starting {
            return;
        }
        self.drops.starting = true;
        while self.drops.job.is_none()
            && !self.drops.waiting.is_empty()
            && !self.merge_held()
            && !self.jobs().iter().any(|j| BLOCKING.contains(&j.kind))
        {
            let Some(req) = self.drops.waiting.pop_front() else {
                break;
            };
            let Some(id) = self.start_job(JobKindRow::ImportMidi, "MIDI Import Failed", |s| {
                s.import_midi(req)
            }) else {
                continue;
            };
            if self.jobs().iter().any(|j| j.id == id) {
                self.drops.job = Some(id);
            }
        }
        self.drops.starting = false;
    }

    /// An import job of this document ended (after its outcome is shown):
    /// the next dropped file starts. A cancelled one empties the queue:
    /// the user stopped the drop.
    pub(crate) fn drop_job_ended(&mut self, id: u64, cancelled: bool) {
        if self.drops.job != Some(id) {
            return;
        }
        self.drops.job = None;
        if cancelled {
            self.drops.waiting.clear();
        }
        self.start_next_drop();
    }
}
