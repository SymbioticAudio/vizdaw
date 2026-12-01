//! One document's external edits (Swift `M/ExternalEditModel.swift:98-352`;
//! plan 5f-3 Rulings 4, 5, 7): Open writes and opens a copy and watches
//! it; each tick imports the copies that are due; Reload imports by hand;
//! closing stops every watch. Imports the tick or the menu start go
//! through [`DocumentModel::try_start_job`], so their banner and a
//! failure's single alert come from `poll_jobs` (pre-flight I7(d)); this
//! model only reads its jobs to know when a stamp was applied. Each
//! document has its own: a watch never crosses documents.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use vizdaw_ffi::{ExternalEditStateRow, JobKindRow, JobStateRow, VizError};

use super::ExternalTools;
use super::watcher::{ExternalEditWatcher, FileStamp};
use crate::alerts::{AlertItem, error_message};
use crate::document::DocumentModel;

pub const OPEN_FAILED_TITLE: &str = "Open in External Editor Failed";
pub const FAILED_TITLE: &str = "External Edit Failed";
pub const GONE_MESSAGE: &str = "The edit copy is gone; Open in External Editor again.";
pub const NO_EDIT_MESSAGE: &str = "This region has no external edit; use Open in External Editor.";
pub const IMPORTING_MESSAGE: &str = "The external edit is being imported.";
pub const WAITING_MESSAGE: &str = "The external edit waits for the media job to finish.";

/// What Reload External Edit (or an import the tick starts) came to
/// (`M/ExternalEditModel.swift:13-25`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalOutcome {
    /// An import started (its job).
    Importing(u64),
    /// Nothing changed since the last import.
    Unchanged,
    /// Not for this region; the message says why.
    Unavailable(String),
    /// The core is busy (an import runs); try again.
    Busy(String),
    /// Refused or gone; the message says why.
    Failed(String),
}

/// An import running.
#[derive(Debug, Clone)]
struct Running {
    job: u64,
    /// The copy imported: a copy Open wrote since is not marked by this
    /// job's end (Task 4 review M3).
    path: PathBuf,
    stamp: FileStamp,
}

/// One document's watches and imports (`:108-136`).
#[derive(Default)]
pub(crate) struct ExternalEdits {
    tools: ExternalTools,
    watchers: BTreeMap<u64, ExternalEditWatcher>,
    running: BTreeMap<u64, Running>,
    /// The stamp each region's copy had when Open wrote it.
    written: HashMap<u64, FileStamp>,
    /// Regions whose import waits on another job; told once (fold check
    /// M1).
    waiting: BTreeSet<u64>,
    /// Regions whose menu Reload met a busy core: the tick retries them
    /// until the core takes the import, without the second's wait or the
    /// skip (Task 4 review I1).
    retries: BTreeSet<u64>,
    closed: bool,
}

impl ExternalEdits {
    fn watch(&mut self, region: u64, path: PathBuf, applied: Option<FileStamp>) {
        if let Some(w) = self.watchers.get_mut(&region) {
            w.stop();
        }
        self.watchers
            .insert(region, ExternalEditWatcher::new(path, applied));
    }

    fn stop_watching(&mut self, region: u64) {
        if let Some(mut w) = self.watchers.remove(&region) {
            w.stop();
        }
        self.retries.remove(&region);
        self.waiting.remove(&region);
    }
}

fn refusal(e: &VizError) -> ExternalOutcome {
    match e {
        VizError::Busy { message } => ExternalOutcome::Busy(message.clone()),
        e => ExternalOutcome::Failed(error_message(e)),
    }
}

impl DocumentModel {
    /// Hands this document the opener, probe and clock (the GPUI app's
    /// live ones; fakes otherwise).
    pub fn set_external_tools(&mut self, tools: ExternalTools) {
        self.external.tools = tools;
    }

    /// The opener, probe and clock this document uses.
    pub fn external_tools(&self) -> &ExternalTools {
        &self.external.tools
    }

    /// Regions whose copy is watched, in order.
    pub fn external_watched(&self) -> Vec<u64> {
        self.external.watchers.keys().copied().collect()
    }

    /// Regions whose edit is being imported, in order.
    pub fn external_importing(&self) -> Vec<u64> {
        self.external.running.keys().copied().collect()
    }

    /// Open in External Editor (`:154-173`): the core writes the copy, the
    /// opener opens it with `app`, and the copy is watched from the stamp
    /// it was written with (Reload right after it is unchanged;
    /// pre-flight I10). A refusal is the error, and nothing is watched. A
    /// failure the system reports later is the alert
    /// [`OPEN_FAILED_TITLE`] at the next tick; the watch stays (the user
    /// can open the copy by hand).
    pub fn external_open(&mut self, region: u64, app: Option<&Path>) -> Result<String, VizError> {
        let row = self.session.open_external(region)?;
        let path = PathBuf::from(&row.path);
        // The stamp the core wrote, read before an editor can rewrite the
        // file (fold check M5); Reload counts it as applied even when the
        // launch below fails (M6).
        let wrote = self.external.tools.probe.stamp(&path);
        match wrote {
            Some(s) => self.external.written.insert(region, s),
            None => self.external.written.remove(&region),
        };
        self.external.tools.opener.open(&path, app)?;
        self.external.watch(region, path, wrote);
        Ok(row.path)
    }

    /// Reload External Edit (`:175-205`): imports the copy now when it
    /// differs from what was imported. `announce`: the import shows its
    /// banner and a failure's alert, as any job (the menu); the channel
    /// answers for itself.
    pub fn external_reload(&mut self, region: u64, announce: bool) -> ExternalOutcome {
        if self.external.closed {
            return ExternalOutcome::Unavailable(NO_EDIT_MESSAGE.into());
        }
        self.external_note_ended();
        if self.external.running.contains_key(&region) {
            return ExternalOutcome::Busy(IMPORTING_MESSAGE.into());
        }
        let row = match self.session.external_edit(region) {
            Ok(ExternalEditStateRow::NoEdit) => {
                return ExternalOutcome::Unavailable(NO_EDIT_MESSAGE.into());
            }
            Ok(ExternalEditStateRow::Gone) => {
                return ExternalOutcome::Failed(GONE_MESSAGE.into());
            }
            Ok(ExternalEditStateRow::Copy { row }) => row,
            Err(e) => return refusal(&e),
        };
        let path = PathBuf::from(&row.path);
        // A watch the region lost or never had (a failed launch, a copy
        // forgotten then undone) starts from the stamp Open wrote, if any
        // (fold check M6).
        if self.external.watchers.get(&region).map(|w| w.path()) != Some(path.as_path()) {
            let written = self.external.written.get(&region).copied();
            self.external.watch(region, path.clone(), written);
        }
        let probe = self.external.tools.probe.clone();
        let Some(w) = self.external.watchers.get(&region) else {
            return ExternalOutcome::Failed(GONE_MESSAGE.into());
        };
        let Some(s) = w.changed_since_applied(probe.as_ref()) else {
            return if probe.stamp(&path).is_none() {
                ExternalOutcome::Failed(GONE_MESSAGE.into())
            } else {
                ExternalOutcome::Unchanged
            };
        };
        self.external_start(region, path, s, announce, announce)
    }

    /// The document's tick (`idle`; `:207-226`): a late open failure is an
    /// alert, ended imports are noted, then each copy with no import
    /// running starts one when a menu Reload waits on it (its copy still
    /// differs from the one applied) or its change is due. Each copy's
    /// stamp is read at most every `STAT_EVERY`. True only when something
    /// changed: a stamp, an import started or ended, an alert or the
    /// status line.
    pub fn external_tick(&mut self) -> bool {
        if self.external.closed {
            return false;
        }
        let mut changed = false;
        if let Some(m) = self.external.tools.opener.late_failures().pop() {
            self.alert = Some(AlertItem::new(OPEN_FAILED_TITLE, m));
            changed = true;
        }
        if self.external.watchers.is_empty() {
            return changed;
        }
        changed |= self.external_note_ended();
        let probe = self.external.tools.probe.clone();
        let now = self.external.tools.clock.now();
        let regions: Vec<u64> = self.external.watchers.keys().copied().collect();
        for region in regions {
            let running = self.external.running.contains_key(&region);
            let retry = self.external.retries.contains(&region);
            let Some(w) = self.external.watchers.get_mut(&region) else {
                continue;
            };
            changed |= w.poll(probe.as_ref(), now);
            if running {
                continue;
            }
            let path = w.path().to_path_buf();
            if retry {
                match w.unapplied() {
                    Some(s) => {
                        let status = self.status.clone();
                        let outcome = self.external_start(region, path, s, true, true);
                        changed |=
                            !matches!(outcome, ExternalOutcome::Busy(_)) || self.status != status;
                    }
                    None => {
                        self.external.retries.remove(&region);
                        self.external.waiting.remove(&region);
                    }
                }
            } else if let Some(s) = w.due(probe.as_ref(), now) {
                let status = self.status.clone();
                let outcome = self.external_start(region, path, s, true, false);
                changed |= !matches!(outcome, ExternalOutcome::Busy(_)) || self.status != status;
            }
        }
        changed
    }

    /// After an untitled project's Save As its copies are in the Trash
    /// (`:228-236`): their watches stop, so none polls a path that never
    /// returns (fold check M7).
    pub fn external_forget_gone(&mut self) {
        let regions: Vec<u64> = self.external.watchers.keys().copied().collect();
        for region in regions {
            if let Ok(ExternalEditStateRow::Copy { .. }) = self.session.external_edit(region) {
                continue;
            }
            self.external.stop_watching(region);
        }
    }

    /// The document closes (`:238-246`): every watch stops; nothing starts
    /// again.
    pub fn external_stop_all(&mut self) {
        let x = &mut self.external;
        x.closed = true;
        for w in x.watchers.values_mut() {
            w.stop();
        }
        x.watchers.clear();
        x.running.clear();
        x.retries.clear();
        x.waiting.clear();
    }

    /// Starts importing `s` of region `region`'s copy at `path`
    /// (`:260-304`). A busy core is no failure (pre-flight I11): a
    /// tick-started import is retried at the next tick while its change
    /// stays due, and a menu Reload's (`retry`) at every tick until the
    /// core takes it (Task 4 review I1); the channel's answers Busy to its
    /// caller. Any other refusal skips `s` (and, announced, is an alert).
    fn external_start(
        &mut self,
        region: u64,
        path: PathBuf,
        s: FileStamp,
        announce: bool,
        retry: bool,
    ) -> ExternalOutcome {
        let arg = path.to_string_lossy().into_owned();
        let started = if announce {
            self.try_start_job(JobKindRow::ExternalEdit, |ss| {
                ss.apply_external_edit(region, arg)
            })
        } else {
            self.session.apply_external_edit(region, arg)
        };
        let x = &mut self.external;
        let e = match started {
            Ok(job) => {
                x.running.insert(
                    region,
                    Running {
                        job,
                        path,
                        stamp: s,
                    },
                );
                x.waiting.remove(&region);
                x.retries.remove(&region);
                return ExternalOutcome::Importing(job);
            }
            Err(e) => e,
        };
        let outcome = refusal(&e);
        if let ExternalOutcome::Busy(_) = outcome {
            // Retried at the next tick; said once (fold check M1).
            if retry {
                x.retries.insert(region);
            }
            if announce && x.waiting.insert(region) {
                self.status = Some(WAITING_MESSAGE.into());
            }
            return outcome;
        }
        x.waiting.remove(&region);
        x.retries.remove(&region);
        if let Some(w) = x.watchers.get_mut(&region) {
            w.skip(s);
        }
        if announce && let ExternalOutcome::Failed(why) = &outcome {
            self.alert = Some(AlertItem::new(FAILED_TITLE, why.clone()));
        }
        self.external_forget_if_gone(region);
        outcome
    }

    /// Notes ended imports (`:306-333`): Done marks the stamp applied;
    /// Failed or Cancelled skips it, the watch kept (pre-flight I7(d),
    /// I8); a region the core forgot stops being watched (pre-flight M10).
    /// True when one ended.
    fn external_note_ended(&mut self) -> bool {
        let mut ended = false;
        let running: Vec<(u64, Running)> = self
            .external
            .running
            .iter()
            .map(|(k, r)| (*k, r.clone()))
            .collect();
        for (region, r) in running {
            let state = match self.session.job(r.job) {
                Ok(j) => j.state,
                Err(VizError::Busy { .. }) => continue,
                Err(_) => {
                    // Not retried every tick (fold check M4).
                    if let Some(w) = self.external.watchers.get_mut(&region) {
                        w.skip(r.stamp);
                    }
                    self.external.running.remove(&region);
                    ended = true;
                    continue;
                }
            };
            if state == JobStateRow::Running {
                continue;
            }
            self.external.running.remove(&region);
            ended = true;
            // Open wrote another copy meanwhile: its watch keeps the stamp
            // Open recorded (Task 4 review M3).
            let Some(w) = self.external.watchers.get_mut(&region) else {
                continue;
            };
            if w.path() != r.path {
                continue;
            }
            if state == JobStateRow::Done {
                w.applied(r.stamp);
            } else {
                w.skip(r.stamp);
                if state == JobStateRow::Failed {
                    self.external_forget_if_gone(region);
                }
            }
        }
        ended
    }

    /// Stops the watch of a region that is gone or whose copy the core
    /// forgot, so later saves in the editor raise nothing (`:335-343`;
    /// pre-flight M10). A copy that is only missing stays watched for its
    /// return.
    fn external_forget_if_gone(&mut self, region: u64) {
        match self.session.external_edit(region) {
            Ok(ExternalEditStateRow::Copy { .. } | ExternalEditStateRow::Gone) => {}
            Ok(ExternalEditStateRow::NoEdit) | Err(_) => self.external.stop_watching(region),
        }
    }
}
