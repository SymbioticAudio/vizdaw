//! Bounce in Place in a session: whether it can run now, what it would do
//! ([`crate::bounce_in_place`]), and the job that makes its files.
//!
//! **A Save while it renders** may store other bytes for a plug-in's
//! settings though nobody changed them, and so may saving or loading a preset.
//! The bounce lands all the same: each time settings are stored, those of a
//! plug-in that nobody had touched are noted as the same sound.

use super::{
    Inner, Session, VizError, edit_open_busy, ffi_guard, mixer, plugins, recording_busy,
    remove_unkept, with_params,
};
use crate::bounce::{BLOCK, bounce_settings, strip_name, tail_frames};
use crate::bounce_in_place::{
    Alike, Gone, InPlaceCheckRow, InPlacePlan, InPlaceReportRow, InPlaceRequestRow, Job, Landed,
    Made, changed, check, command, depends, listed, made_no_sound, once, plan, refused, ridden,
    run, track_name,
};
use crate::jobs::{JobKindRow, JobRow, JobStateRow, row};
use core_host::SlotState;
use core_model::arc_map::ArcMap;
use core_model::automation::AutomationTarget;
use core_model::command::Command;
use core_model::document::Document;
use core_model::ids::{PluginInstanceId, SeqId, StripId};
use core_model::mixer::ParamId;
use core_model::query::bounced::Part;
use core_model::selection::ViewFilter;
use core_model::sequence::Sequence;
#[cfg(feature = "test-hooks")]
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

impl Inner {
    /// Why no Bounce in Place may start now, whatever is chosen.
    pub(super) fn in_place_waits(&self) -> Result<(), VizError> {
        if self.recording.is_some() || self.finishing || self.pending_pass.is_some() {
            return Err(recording_busy());
        }
        if self.history.in_transaction() {
            return Err(edit_open_busy());
        }
        if self
            .jobs
            .pending(&[JobKindRow::Bounce, JobKindRow::BounceInPlace])
        {
            return Err(VizError::Busy {
                message: "A bounce is running.".into(),
            });
        }
        // It may put notes on a source.
        if self.jobs.pending(&[JobKindRow::ImportMidi]) {
            return Err(VizError::Busy {
                message: "Wait for the MIDI import to finish.".into(),
            });
        }
        // So may this one put audio.
        if self.jobs.pending(&[JobKindRow::Import]) {
            return Err(VizError::Busy {
                message: "Wait for the import to finish.".into(),
            });
        }
        self.media_jobs_idle()
    }
}

/// The values each plug-in was sent that the song does not have.
pub(super) type Unsaved = Vec<(PluginInstanceId, Vec<(ParamId, f64)>)>;

/// What is known of a bounce until it lands, besides its job.
pub(super) struct InPlace {
    job: u64,
    /// The sources' names.
    names: Vec<String>,
    /// The channels each is taken from.
    taken: Vec<BTreeSet<StripId>>,
    /// Every channel's name.
    channels: BTreeMap<StripId, String>,
    alike: Alike,
    /// What could not be stored when it began. It is in the render.
    unsaved: Unsaved,
    /// The plug-ins that said since that their settings changed.
    reported: BTreeSet<PluginInstanceId>,
    /// The plug-ins whose window was open at some time since.
    pub(super) windows: BTreeSet<u64>,
    /// The plug-ins that the song automates, and the sequences that say so.
    moved: Option<(ArcMap<SeqId, Sequence>, BTreeSet<PluginInstanceId>)>,
}

impl InPlace {
    /// What the landing waits for, if one of `written`, the controls whose
    /// automation is not in the song yet, is on a channel that was taken: the
    /// new channel gets a copy of its moves. A song that does not play waits
    /// for the hand on the control.
    fn waits_for(&self, written: &BTreeSet<AutomationTarget>, playing: bool) -> Option<String> {
        use AutomationTarget as T;
        let copied = |t: &T| match t {
            T::StripFader(s)
            | T::StripPan(s)
            | T::StripMute(s)
            | T::StripSolo(s)
            | T::SendLevel(s, _) => Some(*s),
            _ => None,
        };
        let strips: BTreeSet<StripId> = written.iter().filter_map(copied).collect();
        let parts = self.names.iter().zip(&self.taken);
        let parts = parts.filter(|(_, taken)| !taken.is_disjoint(&strips));
        let names = once(parts.map(|(name, _)| name.clone()));
        (!names.is_empty()).then(|| wait_text(&names, playing))
    }
}

#[uniffi::export]
impl Session {
    /// What Bounce in Place would do with `r`, and whether it can run now.
    /// Nothing starts and nothing changes. `Err` for a track or region the
    /// sequence does not have.
    pub fn bounce_in_place_check(&self, r: InPlaceRequestRow) -> Result<InPlaceCheckRow, VizError> {
        ffi_guard(|| {
            let mut inner = self.lock_inner();
            inner.refresh_media(self.id, false);
            match inner.in_place_waits() {
                Ok(()) => {}
                Err(VizError::Busy { message }) => return Ok(refused(message)),
                Err(e) => return Err(e),
            }
            let gone = Gone {
                slots: &failed_plugins(self.id, inner.doc())?,
                media: &inner.offline,
            };
            let rate = inner.doc().settings().format.sample_rate;
            let tail_cap = tail_frames(bounce_settings().tail_cap_ms, rate);
            check(inner.doc(), &r, &gone, tail_cap)
        })
    }
}

/// What a bounce that waits says: first what to do, as a narrow window cuts the
/// end off.
fn wait_text(names: &[String], playing: bool) -> String {
    let now = if playing {
        "Stop the song"
    } else {
        "Let go of the control"
    };
    let on = match names.len() {
        1 | 2 => listed(names),
        n => format!("{n} tracks"),
    };
    format!("{now} to add the bounce. It waits for the automation that is being written on {on}.")
}

/// The plug-ins of `doc` that could not load in session `id`, for [`Gone`].
pub(super) fn failed_plugins(
    id: u64,
    doc: &Document,
) -> Result<BTreeSet<PluginInstanceId>, VizError> {
    let slots = mixer::slot_ids(doc);
    plugins::with(id, |p| {
        let Some(p) = p else { return BTreeSet::new() };
        let failed = |id: &PluginInstanceId| matches!(p.state(*id), Some(SlotState::Failed(_)));
        slots.into_iter().filter(failed).collect()
    })
}

#[uniffi::export]
impl Session {
    /// Starts Bounce in Place with `r`, and answers its job. A
    /// [`InPlaceCheckRow::refusal`] is an error, and so is its question unless
    /// `without_missing` says yes to it. A loop's take that has just ended is
    /// waited for.
    pub fn bounce_in_place(
        &self,
        r: InPlaceRequestRow,
        without_missing: bool,
    ) -> Result<u64, VizError> {
        ffi_guard(|| {
            self.settle_loops(Instant::now() + crate::record::FINISH_WAIT)?;
            {
                let mut inner = self.lock_inner();
                self.apply_jobs_after_edit(&mut inner);
                inner.in_place_waits()?;
            }
            let check = self.bounce_in_place_check(r.clone())?;
            let question = check.question.filter(|_| !without_missing);
            if let Some(message) = check.refusal.or(question) {
                return Err(VizError::Model { message });
            }
            let mut inner = self.lock_inner();
            inner.in_place_waits()?;
            self.start_in_place(&mut inner, &r)
        })
    }

    /// What job `job` of [`Session::bounce_in_place`] added, applying it first
    /// when it has just finished. `None` until then, and when it added
    /// nothing: the job's own message says why.
    pub fn bounce_in_place_report(&self, job: u64) -> Option<InPlaceReportRow> {
        ffi_guard(|| {
            let mut inner = self.lock_inner();
            self.apply_jobs_after_edit(&mut inner);
            Ok(inner.in_place_reports.get(&job).cloned())
        })
        .ok()
        .flatten()
    }
}

impl Session {
    fn start_in_place(&self, inner: &mut Inner, r: &InPlaceRequestRow) -> Result<u64, VizError> {
        // What a plug-in was sent and the song does not have is heard too.
        let sent = self.unsaved_moves(inner)?;
        self.capture_all(inner)?;
        let gone = Gone {
            slots: &failed_plugins(self.id, inner.doc())?,
            media: &inner.offline,
        };
        let rate = inner.doc().settings().format.sample_rate;
        let tail_cap = tail_frames(bounce_settings().tail_cap_ms, rate);
        let mut plan = plan(inner.doc(), r, &gone, tail_cap)?;
        for pass in &mut plan.passes {
            pass.doc = with_params(pass.doc.clone(), sent.clone());
        }
        let doc = inner.doc();
        let of = |p: &Part| track_name(doc, plan.seq, p.lane);
        let names = plan.parts.iter().map(of).collect();
        let taken = plan.depends.channels();
        let strips = doc.mixer().strips().keys();
        let channels = strips.map(|s| (*s, strip_name(doc, *s))).collect();
        let alike = Alike::new(doc, &mixer::slot_ids(doc));
        let unsaved = self.unsaved_moves(inner)?;
        let root = inner.made_root(self.id)?;
        let first = plan.passes.first().map(|p| &p.doc);
        let copies = match first.filter(|d| !mixer::slot_ids(d).is_empty()) {
            Some(d) => Some(plugins::start_bounce(self.id, d, f64::from(rate), BLOCK)?),
            None => None,
        };
        let token = copies.as_ref().map(|c| c.token);
        let (cancel_at, fail_import_at) = inner.bounce_hooks();
        let job = Job {
            media: crate::media::files(inner.doc(), &root, &inner.offline, &inner.only_loops),
            lost: crate::loops_out::lost(&inner.offline),
            root,
            reserved: inner.reserved_names(),
            copies: copies.map(Into::into),
            cancel_at,
            fail_import_at,
            plan,
        };
        let spawned = inner.spawn_job(JobKindRow::BounceInPlace, move |progress, cancel| {
            run(job, progress, cancel)
        });
        let id = match spawned {
            Ok(id) => id,
            Err(e) => {
                token.into_iter().for_each(plugins::end_bounce);
                return Err(e);
            }
        };
        inner.bounce_copies = token.map(|t| (id, t));
        inner.in_place = Some(InPlace {
            job: id,
            names,
            taken,
            channels,
            alike,
            unsaved,
            reported: BTreeSet::new(),
            windows: inner.windows.iter().copied().collect(),
            moved: None,
        });
        Ok(id)
    }

    /// The values the plug-ins were sent and the song does not have. An
    /// automated or riding parameter keeps the song's static value, as a
    /// capture keeps it (final review T4-M2; plan 5e-1 Ruling 15).
    pub(super) fn unsaved_moves(&self, inner: &Inner) -> Result<Unsaved, VizError> {
        let slots = mixer::slot_ids(inner.doc());
        let mut kept = core_model::automation::automated_targets(inner.doc());
        kept.extend(inner.riding_params());
        plugins::with(self.id, |p| {
            let Some(p) = p else { return Vec::new() };
            let moves = slots.iter().map(|id| {
                let mut v = p.uncommitted(*id);
                v.retain(|(param, _)| !kept.contains(&(*id, *param)));
                (*id, v)
            });
            moves.filter(|(_, v)| !v.is_empty()).collect()
        })
    }

    /// The plug-ins that were changed since `run` began and whose change the
    /// song may not have yet.
    fn touched(
        &self,
        inner: &Inner,
        run: &InPlace,
    ) -> Result<BTreeSet<PluginInstanceId>, VizError> {
        let mut touched = run.reported.clone();
        let unsaved = self.unsaved_moves(inner)?;
        let new = unsaved.iter().filter(|m| !run.unsaved.contains(m));
        touched.extend(new.map(|(id, _)| *id));
        // A hand on a knob writes automation, which the song has only later.
        touched.extend(inner.riding_params().into_iter().map(|(id, _)| id));
        touched.extend(inner.held.iter().map(|g| g.slot));
        touched.extend(inner.held_own.iter().copied());
        touched.extend(plugins::with(self.id, |p| {
            p.map(|p| p.pending_own_changes()).unwrap_or_default()
        })?);
        Ok(touched)
    }

    /// Before the plug-ins' settings are stored in the song: those that sound
    /// as they did when the running bounce began, for [`Inner::stored`].
    pub(super) fn unchanged_plugins(&self, inner: &Inner) -> BTreeSet<PluginInstanceId> {
        let Some(run) = &inner.in_place else {
            return BTreeSet::new();
        };
        let Ok(touched) = self.touched(inner, run) else {
            return BTreeSet::new();
        };
        let mut same = run.alike.unchanged(inner.doc());
        same.retain(|id| !touched.contains(id));
        same
    }

    /// Puts the files of a finished job in the song, in one undo step, unless
    /// they are no longer what the song plays. Then, and when the step fails,
    /// they are removed and the song stays as it is.
    pub(super) fn land_in_place(
        &self,
        inner: &mut Inner,
        root: &Path,
        job: u64,
        plan: &InPlacePlan,
        files: Result<Vec<Made>, String>,
        problems: Vec<String>,
    ) -> JobRow {
        let kind = JobKindRow::BounceInPlace;
        let run = inner.in_place.take().filter(|r| r.job == job);
        let added = files.and_then(|files| {
            let added = self.add_bounced(inner, plan, &files, run);
            if added.is_err() {
                let keep = inner.kept();
                for f in &files {
                    remove_unkept(root, &f.file.path, &keep);
                }
            }
            let (report, media) = added?;
            inner.in_place_reports.insert(job, report);
            let paths = files.iter().map(|f| f.file.path.clone());
            inner.in_place_files.extend(paths);
            #[cfg(feature = "test-hooks")]
            inner.in_place_made.insert(job, files);
            Ok(media)
        });
        match added {
            Ok(media) => row(job, kind, JobStateRow::Done, None, problems, media),
            Err(why) => row(job, kind, JobStateRow::Failed, Some(why), problems, vec![]),
        }
    }

    /// The undo step of [`Session::land_in_place`]: what it added, and the new
    /// media items; or why it added nothing.
    fn add_bounced(
        &self,
        inner: &mut Inner,
        plan: &InPlacePlan,
        files: &[Made],
        run: Option<InPlace>,
    ) -> Result<(InPlaceReportRow, Vec<u64>), String> {
        if let Some(why) = self.no_longer(inner, plan, run) {
            return Err(why);
        }
        if files.is_empty() {
            return Err(made_no_sound(inner.doc(), plan));
        }
        let before = inner.doc().clone();
        // The new channels get no EQ: the history sees to that.
        let cmd = Command::Bounce(command(plan, files));
        let made = inner.history.execute(&cmd, &ViewFilter::default());
        let landed = Landed {
            plan,
            files,
            before: &before,
            after: inner.doc(),
            report: &made.map_err(|e| e.to_string())?,
        };
        let report = InPlaceReportRow {
            new_lanes: landed.lanes().iter().map(|l| l.0).collect(),
            sentences: landed.sentences(),
        };
        Ok((report, landed.media()))
    }

    /// Why a render of `plan` is not what the song plays now.
    fn no_longer(&self, inner: &Inner, plan: &InPlacePlan, run: Option<InPlace>) -> Option<String> {
        let rate = inner.doc().settings().format.sample_rate;
        let Some((run, touched, failed)) = run.and_then(|run| {
            let touched = self.touched(inner, &run).ok()?;
            Some((run, touched, failed_plugins(self.id, inner.doc()).ok()?))
        }) else {
            return Some("The song could not be compared, so nothing was added.".into());
        };
        let gone = Gone {
            slots: &failed,
            media: &inner.offline,
        };
        let now = depends(
            inner.doc(),
            plan.seq,
            &plan.parts,
            rate,
            plan.tail_cap,
            &gone,
        );
        // A fader that is held on one of its keys, say.
        let written: Vec<_> = inner.unlanded().into_iter().collect();
        let stale = ridden(inner.doc(), plan.seq, &plan.parts, plan.tail_cap, &written);
        let stale = stale.and(changed(&plan.depends, now, &run.alike, &touched));
        let doc = inner.doc();
        stale.sentence(&run.names, |s| match run.channels.get(&s) {
            Some(name) if doc.mixer().strip(s).is_err() => name.clone(),
            _ => strip_name(doc, s),
        })
    }
}

impl Inner {
    /// What a finished Bounce in Place waits for before it can land.
    /// `playing`: the song plays.
    pub(super) fn in_place_wait(&self, playing: bool) -> Option<String> {
        let run = self.in_place.as_ref()?;
        let ready = self.in_place_not_ready().is_none();
        ready.then(|| run.waits_for(&self.unlanded(), playing))?
    }

    /// The Bounce in Place that still renders.
    pub(super) fn in_place_not_ready(&self) -> Option<u64> {
        let run = self.in_place.as_ref()?;
        (!self.jobs.ready(run.job)).then_some(run.job)
    }

    /// The plug-ins `dirty` said that their settings changed. Some say so
    /// whenever the song's automation moves them. That is no change; but the
    /// user may have made one in the plug-in's window, so it only passes for
    /// automation if no window was open.
    pub(super) fn plugins_reported(&mut self, dirty: &[PluginInstanceId]) {
        let doc = self.history.doc();
        let Some(run) = &mut self.in_place else {
            return;
        };
        if dirty.is_empty() {
            return;
        }
        // Some report at every tick while the song plays.
        let moved = run.moved.take();
        let moved = moved.filter(|(of, _)| of.ptr_eq(doc.sequences()));
        let (_, moved) = run.moved.insert(moved.unwrap_or_else(|| {
            let moved = core_model::automation::automated_targets(doc);
            let moved = moved.iter().map(|(slot, _)| *slot).collect();
            (doc.sequences().clone(), moved)
        }));
        let counts = |id: &PluginInstanceId| run.windows.contains(&id.0) || !moved.contains(id);
        let new: Vec<_> = dirty.iter().copied().filter(counts).collect();
        run.reported.extend(new);
    }

    /// The plug-ins' settings were stored; those of `unchanged` sound as
    /// before.
    pub(super) fn stored(&mut self, unchanged: &BTreeSet<PluginInstanceId>) {
        let doc = self.history.doc();
        if let Some(run) = &mut self.in_place {
            run.alike.add(doc, unchanged);
        }
    }

    /// The same, in the version right before the last step.
    pub(super) fn stored_before(&mut self, unchanged: &BTreeSet<PluginInstanceId>) {
        if let (Some(run), Some(before)) = (&mut self.in_place, self.history.before_last_step()) {
            run.alike.add(before, unchanged);
        }
    }

    /// The next bounce's test hooks: where it cancels itself, and which file
    /// it cannot write.
    pub(super) fn bounce_hooks(&mut self) -> (Option<f32>, Option<usize>) {
        #[cfg(feature = "test-hooks")]
        return (
            self.bounce_cancel_at.take(),
            self.bounce_fail_import_at
                .take()
                .and_then(|k| usize::try_from(k).ok()),
        );
        #[cfg(not(feature = "test-hooks"))]
        (None, None)
    }
}

#[cfg(feature = "test-hooks")]
impl Session {
    /// The files that job `job` of [`Session::bounce_in_place`] left in the
    /// song's folder (test hook): each file's part, counted from the top
    /// track, its channel, its first frame's place, its path, and whether its
    /// tail was cut. Not exported to Swift.
    pub fn debug_in_place_made(&self, job: u64) -> Vec<(usize, StripId, Tick, String, bool)> {
        let inner = self.lock_inner();
        let made = inner.in_place_made.get(&job).into_iter().flatten();
        made.map(|m| (m.part, m.from, m.tick, m.file.path.clone(), m.tail_cut))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::wait_text;

    #[test]
    fn many_tracks_are_counted() {
        let names = ["Pad", "Bass", "Keys"].map(String::from);
        let on = |n: usize| {
            let text = wait_text(&names[..n], true);
            let start = "Stop the song to add the bounce. It waits for the automation that is \
                         being written on ";
            text.strip_prefix(start).expect("the start").to_owned()
        };
        assert_eq!(on(1), "Pad.");
        assert_eq!(on(2), "Pad and Bass.");
        assert_eq!(on(3), "3 tracks.");
        assert!(wait_text(&names, false).starts_with("Let go of the control to add"));
    }
}
