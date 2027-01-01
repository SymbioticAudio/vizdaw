//! To Track in a session (looper design, "To track"): the files are made by
//! a job, like a bounce's, so neither the song nor its window waits for them.
//! When they are there, one undo step puts the tracks in the song, and the
//! looper's own copy stops. Until then nothing has changed, so a failure or a
//! cancel leaves everything as it was.

use super::looper::{BOTH, WAIT, index, not_a_looper, row_of, set_of};
use super::{
    Inner, Session, VizError, edit_open_busy, ffi_guard, host, recording_busy, remove_unkept,
};
use crate::jobs::{JobKindRow, JobRow, JobStateRow, row};
use crate::loop_to_track::{Job, Plan, effects_not_copied, loop_name, plan, run};
use crate::looper::ToTrackReport;
use core_dsp::looper::{LoopId, Press};
use core_engine::schedule::TempoTable;
use core_media::import::Imported;
use core_model::command::Command;
use core_model::ids::{AnyId, PluginInstanceId, SeqId};
use core_model::looper::{LoopPlace, LoopRow};
use core_model::selection::ViewFilter;
use core_model::time::Tick;
use std::path::Path;
use std::time::Instant;

/// Loop `loop_` of a looper: 0 is Loop 1.
fn loop_id(loop_: u8) -> Result<LoopId, VizError> {
    let id = BOTH.get(usize::from(loop_)).copied();
    id.ok_or_else(|| crate::events::bad("a looper has Loop 1 and Loop 2"))
}

impl Inner {
    /// Where the song was heard when a press was made at `host_time_ns` (0:
    /// now), and in which sequence.
    pub(super) fn playhead(&self, id: u64, host_time_ns: u64) -> Option<(SeqId, Tick)> {
        let Some((seq, tick)) = host::position(id) else {
            let seq = self.selected_seq()?;
            return Some((seq, self.cursor.unwrap_or(Tick::ZERO)));
        };
        let late = crate::clock::now_ns().saturating_sub(host_time_ns);
        if host_time_ns == 0 || late == 0 || !host::transport_playing(id) {
            return Some((seq, tick));
        }
        let Ok(s) = self.doc().sequence(seq) else {
            return Some((seq, tick));
        };
        let rate = f64::from(self.doc().settings().format.sample_rate);
        let table = TempoTable::build(&s.tempo, -s.start_offset, rate);
        // The cast saturates.
        let late = (late as f64 / 1e9 * rate) as u64;
        let at = table.tick_to_frame(tick).saturating_sub(late);
        Some((seq, table.frame_to_tick(at)))
    }

    /// What To Track would make now, and whether the loop can be had.
    pub(super) fn plan_to_track(
        &self,
        slot: PluginInstanceId,
        id: LoopId,
        split: bool,
        at: Option<(SeqId, Tick)>,
    ) -> Result<Plan, VizError> {
        if set_of(self.doc(), slot).is_none() {
            return Err(not_a_looper());
        }
        if let Some(why) = self.loops.not_whole(slot, id) {
            return Err(why);
        }
        let at = at.ok_or_else(|| crate::events::bad("the song has no sequence"))?;
        let plan = plan(self.doc(), slot, id, split, at, self.looped)
            .map_err(|why| crate::events::bad(&why))?;
        let lost = crate::loops_out::lost(&self.offline);
        for l in &plan.row.layers {
            let item = self.doc().media().get(&l.media);
            if lost.contains(&l.media) || item.is_none() {
                let name = item.map_or("A layer", |i| i.name.as_str());
                let why = crate::loops_out::offline(name);
                return Err(crate::events::bad(&why));
            }
        }
        Ok(plan)
    }
}

impl Session {
    /// Puts loop `loop_` (0 is Loop 1) of looper `slot` on a new audio track,
    /// or with `split` each layer that is heard on one of its own. The playhead
    /// counts as it was at `host_time_ns` (0: now). Returns the job that makes
    /// the files; [`Session::looper_to_track_report`] says what it made. The
    /// loop stops when the tracks are there, and is kept.
    ///
    /// `Busy` while the loop records, while the song records, inside an open
    /// edit and while a job of another kind reads or writes the song's media. A take
    /// that has just ended is in it: the call waits for that.
    pub fn looper_to_track(
        &self,
        slot: u64,
        loop_: u8,
        split: bool,
        host_time_ns: u64,
    ) -> Result<u64, VizError> {
        ffi_guard(|| {
            let (slot, id) = (PluginInstanceId(slot), loop_id(loop_)?);
            // Before anything is waited for.
            let at = {
                let inner = self.lock_inner();
                if inner.closed {
                    return Err(crate::events::bad("this project was closed"));
                }
                inner.playhead(self.id, host_time_ns)
            };
            self.settle_loops(Instant::now() + WAIT)?;
            let mut inner = self.lock_inner();
            if inner.recording.is_some() || inner.finishing || inner.pending_pass.is_some() {
                return Err(recording_busy());
            }
            if inner.history.in_transaction() {
                return Err(edit_open_busy());
            }
            self.apply_jobs_after_edit(&mut inner);
            inner.refresh_media(self.id, false);
            let plan = inner.plan_to_track(slot, id, split, at)?;
            // Two loops can be asked for one after the other.
            inner.media_jobs_idle_but(&[JobKindRow::LoopToTrack])?;
            let media = inner.doc().media();
            let layers = plan.row.layers.iter();
            let job = Job {
                items: layers
                    .filter_map(|l| media.get(&l.media).cloned())
                    .collect(),
                plan,
                root: inner.made_root(self.id)?,
                reserved: inner.reserved_names(),
            };
            inner.spawn_job(JobKindRow::LoopToTrack, move |progress, cancel| {
                run(job, progress, cancel)
            })
        })
    }

    /// What job `job` of [`Session::looper_to_track`] made, applying it first
    /// when it has just finished; `None` until then, or when it made nothing.
    pub fn looper_to_track_report(&self, job: u64) -> Result<Option<ToTrackReport>, VizError> {
        ffi_guard(|| {
            let mut inner = self.lock_inner();
            self.apply_jobs_after_edit(&mut inner);
            Ok(inner.to_track_results.get(&job).cloned())
        })
    }

    /// Puts the files of a finished job in the song, and stops the loop.
    pub(super) fn land_to_track(
        &self,
        inner: &mut Inner,
        root: &Path,
        job: u64,
        plan: &Plan,
        files: Result<Vec<Imported>, String>,
    ) -> JobRow {
        let kind = JobKindRow::LoopToTrack;
        let failed = |why| row(job, kind, JobStateRow::Failed, Some(why), vec![], vec![]);
        let files = match files {
            Ok(files) => files,
            Err(why) => return failed(why),
        };
        match self.add_loop_tracks(inner, plan, &files) {
            Ok(report) => {
                let made = report.tracks.iter().map(|l| l.0).collect();
                inner.to_track_results.insert(job, report);
                row(job, kind, JobStateRow::Done, None, vec![], made)
            }
            Err(e) => {
                let keep = inner.kept();
                for f in &files {
                    remove_unkept(root, &f.path, &keep);
                }
                failed(e.to_string())
            }
        }
    }

    fn add_loop_tracks(
        &self,
        inner: &mut Inner,
        plan: &Plan,
        files: &[Imported],
    ) -> Result<ToTrackReport, VizError> {
        let rate = inner.doc().settings().format.sample_rate;
        if files.iter().any(|f| f.sample_rate != rate) {
            return Err(crate::events::bad(
                "the song's sample rate has changed; use To Track again",
            ));
        }
        let (slot, id) = (plan.slot, plan.id);
        // The loop as it was put on the tracks stops. What was recorded on it
        // or shown since is on no track, and one with another level, Half or
        // Reverse is not what is on the track: they play on.
        let records = inner.loops.records(slot, id);
        let same = row_of(inner.doc(), slot, id).is_some_and(|r| {
            let shown = usize::from(r.shown);
            let sound = |r: &LoopRow| (r.level_db, r.half, r.reverse);
            shown == plan.row.layers.len()
                && r.layers.iter().take(shown).eq(&plan.row.layers)
                && sound(&r) == sound(&plan.row)
        });
        let stops = same && !records;
        let set = set_of(inner.doc(), slot).ok_or_else(not_a_looper)?;
        let places = set.loops.each_ref().map(|l| LoopPlace {
            on: l.on,
            offset_beats: l.offset_beats,
        });
        if stops {
            // Before the step, so that its Undo starts nothing.
            let mut off = places;
            if let Some(p) = off.get_mut(index(id)) {
                p.on = false;
            }
            inner.history.capture_loops(slot, off)?;
        }
        crate::bundled::arm(&mut inner.history);
        let cmd = Command::Looper(plan.command(files));
        let made = match inner.history.execute(&cmd, &ViewFilter::default()) {
            Ok(made) => made,
            Err(e) => {
                if stops {
                    let _ = inner.history.capture_loops(slot, places);
                }
                return Err(e.into());
            }
        };
        if stops {
            // Where no block comes it waits for the next one. A looper the
            // engine does not have yet takes it from the song.
            let has = inner.loops.has(slot);
            if self.press_now(inner, slot, Press::StopLoop(id), 0).is_err() && has {
                inner.news.problems.push(format!(
                    "{} could not be stopped: it may sound beside its new track.",
                    loop_name(id)
                ));
            }
        }
        let lanes = made.created.iter().filter_map(|c| match c {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        Ok(ToTrackReport {
            loop_: index(id) as u8,
            tracks: lanes.collect(),
            split: plan.split,
            copies: plan.copies.len(),
            in_range: plan.in_range,
            // The output may have changed since the plan.
            effects_not_copied: effects_not_copied(inner.doc(), slot, id),
            warnings: made.warnings,
        })
    }
}
