//! Background jobs (plan 5a Ruling 15): imports and conversions run on
//! their own threads with progress and cancellation; the session applies
//! a finished job's result under its lock, as one undo step.

use crate::error::VizError;
use core_media::import::Imported;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::thread::JoinHandle;

/// The stack of a job thread.
const JOB_STACK_BYTES: usize = 16 << 20;

/// What a job does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum JobKindRow {
    /// Import Audio.
    Import,
    /// Convert media to the project format.
    Convert,
    /// Change the project format.
    Format,
    /// Relink media (a chosen file, or a folder search; plan 5b).
    Relink,
    /// Bounce (plan 5f-2).
    Bounce,
    /// Import an external edit (plan 5f-3).
    ExternalEdit,
    /// Import a MIDI file (plan 6a).
    ImportMidi,
    /// Export MIDI files (plan 6a).
    ExportMidi,
    /// Export the project for another DAW (plan 6b).
    ExportProject,
    /// Export a DAWproject file (plan 6d L1).
    ExportDawproject,
    /// Import a DAWproject file as a new project (plan 6d L1).
    ImportProject,
    /// Merge a returning DAWproject file into the project (plan 6e Task 8).
    MergeDawproject,
    /// Export an AAF folder (plan 6f Task 5).
    ExportAaf,
    /// Import an AAF file, as a new project or into this one (plan 6f
    /// Task 5).
    ImportAaf,
    /// Import a folder of stems as a new project (stems import, Task 5).
    ImportStems,
    /// Put a loop on new tracks (To Track).
    LoopToTrack,
    /// Bounce in Place.
    BounceInPlace,
}

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum JobStateRow {
    /// Working.
    Running,
    /// Applied.
    Done,
    /// Nothing changed; `message` says why.
    Failed,
    /// Cancelled; nothing changed.
    Cancelled,
}

/// A job as the app sees it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct JobRow {
    /// Job ID.
    pub id: u64,
    /// Kind.
    pub kind: JobKindRow,
    /// 0–1.
    pub progress: f32,
    /// State.
    pub state: JobStateRow,
    /// Why it failed; or what a job that still runs waits for.
    pub message: Option<String>,
    /// Files that failed while the rest went on ("name: why").
    pub problems: Vec<String>,
    /// Media items it created.
    pub created: Vec<u64>,
    /// What a MIDI import or export did (plan 6a).
    #[uniffi(default = None)]
    pub report: Option<crate::interchange::ReportRow>,
    /// The absolute paths an export put in place (plan 6a).
    #[uniffi(default)]
    pub written: Vec<String>,
    /// What a DAWproject merge does (plan 6e Task 8): set on a Done
    /// merge job of any step.
    #[uniffi(default = None)]
    pub merge: Option<crate::dawproject::MergePreviewRow>,
}

/// Where imported audio goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ImportTargetRow {
    /// Sequence.
    pub seq: u64,
    /// Lane (`None`: new lanes; Ruling 19).
    pub lane: Option<u64>,
    /// Tick (a negative tick imports at 0).
    pub tick: i64,
}

/// A job thread's result, applied by the session.
#[derive(Debug)]
pub enum Work {
    /// Per source file: what it became, or why it failed.
    Import {
        /// `(file name, result)` per source, in order.
        files: Vec<(String, Result<Vec<Imported>, String>)>,
        /// Where regions go.
        target: Option<ImportTargetRow>,
    },
    /// Converted files per media item (Task 11): `(item, result)`.
    Convert {
        /// The kind (Convert or Format).
        kind: JobKindRow,
        /// The format change, if any.
        format: Option<core_model::format::AudioFormat>,
        /// `(media, converted file or error)`.
        files: Vec<(core_model::ids::MediaId, Result<Imported, String>)>,
    },
    /// Relink targets per media item (plan 5b Rulings 9, 10).
    Relink {
        /// `(item, its new file or why not)`.
        files: Vec<(core_model::ids::MediaId, Result<RelinkFile, String>)>,
    },
    /// A bounce (plan 5f-2 Rulings 9, 12): its project imports, the files
    /// it exported (already renamed into place) and its problems.
    Bounce {
        /// Per source: what its project import became (empty without "Add to project").
        files: Vec<(String, Result<Vec<Imported>, String>)>,
        /// Where regions go.
        target: Option<ImportTargetRow>,
        /// The files written outside the project, in source order.
        exported: Vec<crate::bounce::BouncedFileRow>,
        /// Clipped samples, placeholders, plugins without offline mode,
        /// underruns, offline media (Rulings 6–8, 13).
        problems: Vec<String>,
        /// A rename failed after `exported` were in place (Ruling 12): the
        /// job is Failed with this message, its files still reported.
        failed: Option<String>,
    },
    /// An external edit's import (plan 5f-3 Ruling 6).
    ExternalEdit {
        /// The region it relinks.
        event: core_model::ids::EventId,
        /// The item the edit started from (`ExternalEdit { from }`).
        from: core_model::ids::MediaId,
        /// What the copy became (more than one item: a file wider than
        /// stereo), or why not.
        file: Result<Vec<Imported>, String>,
    },
    /// A parsed MIDI file and where it lands (plan 6a), applied as one
    /// undo step.
    ImportMidi {
        /// The file (boxed: it is large), or why it could not be read.
        result: Result<Box<core_io::midi_in::MidiImport>, String>,
        /// Where and how it lands.
        place: core_io::midi_in::Placement,
        /// Co-Producer asked for it (final review C1): into a sequence
        /// without events the song's tempo and meter stay.
        co_producer: bool,
    },
    /// A MIDI or DAWproject export's files (plans 6a, 6d): already in
    /// place; the row's kind says which export it was.
    ExportMidi {
        /// The report, or why the export failed.
        result: Result<core_io::report::Report, String>,
        /// The files put in place, in order (also when a later one failed).
        written: Vec<String>,
    },
    /// An export for another DAW (plan 6b Ruling 7, F1): its folder is in
    /// place on `Ok`; the "Add" imports are applied only then, and
    /// discarded otherwise.
    ExportForDaw {
        /// Per stem: what its "Add" import became (empty without "Add").
        files: Vec<(String, Result<Vec<Imported>, String>)>,
        /// Where regions go.
        target: Option<ImportTargetRow>,
        /// The report, or why the export failed (`"Cancelled"`: it was
        /// cancelled).
        result: Result<core_io::report::Report, String>,
        /// The export folder, once it is in place.
        written: Vec<String>,
    },
    /// A DAWproject import (plan 6d Task 10): the media it made (removed
    /// unless applied) and the plan.
    ImportProject {
        /// `(audio file name, the items it became)` per file converted,
        /// in order.
        files: Vec<(String, Result<Vec<Imported>, String>)>,
        /// The mapped import (boxed: it is large), or why there is none
        /// (`"Cancelled"`: it was cancelled).
        result: Result<Box<core_io::dawproject::import::DpImport>, String>,
    },
    /// A DAWproject merge (plan 6e Task 8): the media it made (removed
    /// unless the merged history keeps it) and the merge.
    MergeDawproject {
        /// `(audio file name, the items it became)` per file converted,
        /// in order.
        files: Vec<(String, Result<Vec<Imported>, String>)>,
        /// The merge (boxed: it is large), or why there is none
        /// (`"Cancelled"`: it was cancelled).
        result: Result<Box<crate::dawproject::Merged>, String>,
    },
    /// An AAF export (plan 6f Task 5): its folder is in place on `Ok`.
    ExportAaf {
        /// The report, or why the export failed.
        result: Result<core_io::report::Report, String>,
        /// The export folder, once it is in place.
        written: Vec<String>,
    },
    /// An AAF import (plan 6f Task 5): the media it made (removed unless
    /// applied) and the mapped import.
    ImportAaf {
        /// `(audio file name, the items it became)` per file converted,
        /// joined or split, in order.
        files: Vec<(String, Result<Vec<Imported>, String>)>,
        /// The mapped import (boxed: it is large), or why there is none
        /// (`"Cancelled"`: it was cancelled).
        result: Result<Box<crate::aaf::AafImported>, String>,
    },
    /// A stems import (stems import, Task 5): the media it made (removed
    /// unless applied) and what is to be made of it.
    ImportStems {
        /// `(audio file name, the items it became)` per file converted,
        /// in order.
        files: Vec<(String, Result<Vec<Imported>, String>)>,
        /// The tracks and maps (boxed: they are large), or why there are
        /// none (`"Cancelled"`: it was cancelled).
        result: Result<Box<crate::stems::StemsImported>, String>,
    },
    /// Loop to Track.
    LoopToTrack {
        /// What is to be made.
        plan: Box<crate::loop_to_track::Plan>,
        /// A file for each track, or why there are none.
        files: Result<Vec<Imported>, String>,
    },
    /// Bounce in Place.
    BounceInPlace {
        /// What was bounced.
        plan: Box<crate::bounce_in_place::InPlacePlan>,
        /// A file for each channel that sounded, or why there are none.
        files: Result<Vec<crate::bounce_in_place::Made>, String>,
        /// What else to say: plug-ins that could not load, a disk that fell
        /// behind.
        problems: Vec<String>,
    },
    /// Cancelled before it finished (whatever it wrote is removed).
    Cancelled,
}

impl Work {
    /// Whether applying it changes the song. An export has done its work, and
    /// a failure has none.
    fn changes_song(&self) -> bool {
        match self {
            Work::Import { files, .. } => files.iter().any(|(_, r)| r.is_ok()),
            Work::Convert { format, files, .. } => {
                format.is_some() || files.iter().any(|(_, r)| r.is_ok())
            }
            Work::Relink { files } => files.iter().any(|(_, r)| r.is_ok()),
            Work::Bounce { files, .. } => files.iter().any(|(_, r)| r.is_ok()),
            Work::ExternalEdit { file, .. } => file.is_ok(),
            Work::ImportMidi { result, .. } => result.is_ok(),
            Work::ExportForDaw { files, result, .. } => {
                result.is_ok() && files.iter().any(|(_, r)| r.is_ok())
            }
            Work::ImportProject { result, .. } => result.is_ok(),
            Work::ImportAaf { result, .. } => result.is_ok(),
            Work::ImportStems { result, .. } => result.is_ok(),
            Work::LoopToTrack { files, .. } => files.is_ok(),
            Work::BounceInPlace { files, .. } => files.is_ok(),
            // A merge is never swapped in while the song records: it fails
            // at once, in words of its own.
            Work::MergeDawproject { .. }
            | Work::ExportMidi { .. }
            | Work::ExportAaf { .. }
            | Work::Cancelled => false,
        }
    }
}

/// A job whose thread has ended, to be applied.
#[derive(Debug)]
pub struct Finished {
    /// The job.
    pub id: u64,
    /// Its kind.
    pub kind: JobKindRow,
    /// What it made.
    pub work: Work,
    /// Co-Producer started it in the request still open.
    pub co_producer: bool,
    /// It was cancelled while its work waited to be applied: that is to be
    /// removed.
    pub dropped: bool,
}

/// A file in `Media/` a media item is to be relinked to.
#[derive(Debug, Clone)]
pub struct RelinkFile {
    /// The file.
    pub file: Imported,
    /// The job wrote it (else it was already in `Media/`, and it is never
    /// removed when the relink is not applied).
    pub made: bool,
}

struct Job {
    kind: JobKindRow,
    /// Started while Co-Producer acted (plan 8c Ruling 6): its document
    /// change lands in that request while it is still open.
    co_producer: bool,
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<Work>>,
    /// Its work, while that waits for a recording or for automation that is
    /// being written.
    waits: Option<Work>,
    /// What a waiting Bounce in Place says it waits for.
    waits_for: Option<String>,
    row: Option<JobRow>,
}

/// A session's jobs.
#[derive(Default)]
pub struct Jobs {
    next: u64,
    list: BTreeMap<u64, Job>,
    /// While set, job threads wait before they start (test hook:
    /// `Session::debug_hold_jobs`).
    held: Arc<AtomicBool>,
    /// Jobs started and not applied yet (running, or finished and
    /// waiting). Shared with job threads: a relink adopts a file in
    /// `Media/` in place only while no other job is unapplied, so it
    /// never adopts a file such a job wrote and may still remove (Task 6
    /// review m1).
    unapplied: Arc<AtomicUsize>,
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("count", &self.list.len())
            .finish()
    }
}

impl Jobs {
    /// Starts `work` on a thread; it gets a progress cell (f32 bits) and
    /// the cancel flag. `co_producer`: started while Co-Producer acted.
    pub fn spawn(
        &mut self,
        kind: JobKindRow,
        co_producer: bool,
        work: impl FnOnce(&AtomicU32, &AtomicBool) -> Work + Send + 'static,
    ) -> Result<u64, VizError> {
        self.next += 1;
        let id = self.next;
        let progress = Arc::new(AtomicU32::new(0f32.to_bits()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c) = (Arc::clone(&progress), Arc::clone(&cancel));
        let held = Arc::clone(&self.held);
        self.unapplied.fetch_add(1, Ordering::SeqCst);
        let thread = std::thread::Builder::new()
            .name(format!("vizdaw-job-{id}"))
            // A large document's model and export need more than the
            // default 2 MiB (plan 6d Task 7 carry).
            .stack_size(JOB_STACK_BYTES)
            .spawn(move || {
                while held.load(Ordering::Relaxed) && !c.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                work(&p, &c)
            })
            .map_err(|e| {
                self.unapplied.fetch_sub(1, Ordering::SeqCst);
                VizError::Io {
                    message: format!("job thread: {e}"),
                }
            })?;
        self.list.insert(
            id,
            Job {
                kind,
                co_producer,
                progress,
                cancel,
                thread: Some(thread),
                waits: None,
                waits_for: None,
                row: None,
            },
        );
        Ok(id)
    }

    /// True while a job has not been applied yet (running, or finished
    /// and waiting for the next `idle`/`job`).
    pub fn busy(&self) -> bool {
        self.list.values().any(|j| j.row.is_none())
    }

    /// True while a job of one of `kinds` has not been applied yet.
    pub fn pending(&self, kinds: &[JobKindRow]) -> bool {
        self.list
            .values()
            .any(|j| j.row.is_none() && kinds.contains(&j.kind))
    }

    /// True when no job thread is still working (finished jobs may still
    /// wait to be applied; test hook).
    pub fn settled(&self) -> bool {
        self.list
            .values()
            .all(|j| j.thread.as_ref().is_none_or(JoinHandle::is_finished))
    }

    /// Whether job `id` is finished and not applied yet.
    pub fn ready(&self, id: u64) -> bool {
        self.list.get(&id).is_some_and(|j| {
            j.waits.is_some() || j.thread.as_ref().is_some_and(JoinHandle::is_finished)
        })
    }

    /// Holds new and waiting job threads before they start (`true`) or
    /// lets them go (test hook).
    pub fn set_held(&self, on: bool) {
        self.held.store(on, Ordering::Relaxed);
    }

    /// Asks job `id` to stop.
    pub fn cancel(&self, id: u64) {
        if let Some(j) = self.list.get(&id) {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The finished jobs' work, to apply (each once; a panicked thread
    /// becomes a failure row at once). While the song `records`, work that
    /// changes the song waits here, and its job still counts as running. So
    /// does a Bounce in Place while there is something that it waits for.
    /// `not_ready`: a job that had not finished when the song was asked about
    /// it. It is left alone until the next time.
    pub fn finished(
        &mut self,
        records: bool,
        in_place: Option<&str>,
        not_ready: Option<u64>,
    ) -> Vec<Finished> {
        let mut out = Vec::new();
        let list = self.list.iter_mut();
        for (id, j) in list.filter(|(id, _)| Some(**id) != not_ready) {
            let why = in_place.filter(|_| j.kind == JobKindRow::BounceInPlace);
            let hold = records || why.is_some();
            if j.thread.as_ref().is_some_and(JoinHandle::is_finished) {
                match j.thread.take().map(JoinHandle::join) {
                    Some(Ok(w)) if hold && w.changes_song() => j.waits = Some(w),
                    Some(Ok(work)) => out.push(Finished {
                        id: *id,
                        kind: j.kind,
                        work,
                        co_producer: j.co_producer,
                        dropped: false,
                    }),
                    _ => {
                        self.unapplied.fetch_sub(1, Ordering::SeqCst);
                        j.row = Some(row(
                            *id,
                            j.kind,
                            JobStateRow::Failed,
                            Some("the job panicked".into()),
                            vec![],
                            vec![],
                        ));
                    }
                }
            }
            let dropped = j.cancel.load(Ordering::Relaxed);
            if (dropped || !hold)
                && let Some(work) = j.waits.take()
            {
                out.push(Finished {
                    id: *id,
                    kind: j.kind,
                    work,
                    co_producer: j.co_producer,
                    dropped,
                });
            }
            let waits = j.waits.is_some();
            j.waits_for = why.filter(|_| waits).map(Into::into);
        }
        out
    }

    /// A Co-Producer request ended or began: no job started before now
    /// belongs to the open request (plan 8c Ruling 6).
    pub fn forget_co_producer(&mut self) {
        for j in self.list.values_mut() {
            j.co_producer = false;
        }
    }

    /// Records how job `id` ended.
    pub fn finish(&mut self, id: u64, row: JobRow) {
        if let Some(j) = self.list.get_mut(&id) {
            if j.row.is_none() {
                self.unapplied.fetch_sub(1, Ordering::SeqCst);
            }
            j.row = Some(row);
        }
    }

    /// The count of unapplied jobs, for job threads (see `unapplied`).
    pub fn unapplied(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.unapplied)
    }

    /// Job `id` as a row.
    pub fn row(&self, id: u64) -> Option<JobRow> {
        let j = self.list.get(&id)?;
        Some(j.row.clone().unwrap_or_else(|| {
            let p = f32::from_bits(j.progress.load(Ordering::Relaxed));
            let mut r = row(
                id,
                j.kind,
                JobStateRow::Running,
                j.waits_for.clone(),
                vec![],
                vec![],
            );
            r.progress = p;
            r
        }))
    }

    /// Cancels every job and waits for the threads (the session closes): the
    /// work that was never applied.
    pub fn shutdown(&mut self) -> Vec<Work> {
        for j in self.list.values() {
            j.cancel.store(true, Ordering::Relaxed);
        }
        self.list
            .values_mut()
            .filter_map(|j| match j.thread.take() {
                Some(t) => t.join().ok(),
                None => j.waits.take(),
            })
            .collect()
    }
}

/// A row with every field given.
pub fn row(
    id: u64,
    kind: JobKindRow,
    state: JobStateRow,
    message: Option<String>,
    problems: Vec<String>,
    created: Vec<u64>,
) -> JobRow {
    JobRow {
        id,
        kind,
        progress: if state == JobStateRow::Running {
            0.0
        } else {
            1.0
        },
        state,
        message,
        problems,
        created,
        report: None,
        written: Vec::new(),
        merge: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It may have finished since the song was asked what it waits for.
    #[test]
    fn a_bounce_that_was_not_ready_is_left_for_the_next_time() {
        let mut jobs = Jobs::default();
        let kind = JobKindRow::BounceInPlace;
        let id = jobs.spawn(kind, false, |_, _| Work::Cancelled).unwrap();
        while !jobs.ready(id) {
            std::thread::yield_now();
        }
        assert!(jobs.finished(false, None, Some(id)).is_empty());
        assert!(jobs.ready(id) && jobs.busy());
        let taken = jobs.finished(false, None, None);
        assert_eq!(taken.iter().map(|f| f.id).collect::<Vec<_>>(), [id]);
    }
}
