//! The 26.0.0 release fixes' session methods (plan release-fixes Tasks 4,
//! 6–8), kept out of `session.rs`: that file gains only `mod fixes;` and
//! one-line hooks.

use super::{Inner, Session};
use crate::automation::TouchHolder;
use crate::error::VizError;
use crate::events::{AutomationTargetRow, automation_target_of};
use crate::guard::ffi_guard;
use core_control::registry::ArgValue;
use core_model::automation::AutomationTarget;

/// The most targets one [`Session::heard_values`] call reads.
const MAX_HEARD_TARGETS: usize = 4096;

impl Session {
    /// False for a PluginParam its plug-in marks non-automatable: the
    /// touch then takes the static/live path, never Write (no lane).
    pub(super) fn may_write(&self, _inner: &Inner, t: AutomationTarget) -> bool {
        if !matches!(t, AutomationTarget::PluginParam(..)) {
            return true;
        }
        // A parameter the host does not list now (or a busy registry)
        // keeps the old behaviour.
        crate::automation::param_info(self.id, t).is_none_or(|p| p.automatable)
    }
}

/// `v` (normalised) in the units the mixer shows `t` in: dB for a fader
/// (a VCA's too) or a send, −1 to 1 for a pan, else as it is (0 or 1 for mute and solo,
/// 0–1 for a plug-in parameter).
fn shown(t: AutomationTarget, v: f64) -> f64 {
    use core_model::automation::{fader_db, pan_of};
    match t {
        AutomationTarget::StripFader(_)
        | AutomationTarget::SendLevel(..)
        | AutomationTarget::VcaFader(_) => fader_db(v),
        AutomationTarget::StripPan(_) => pan_of(v),
        _ => v,
    }
}

/// Release fixes (plan release-fixes Task 4).
#[uniffi::export]
impl Session {
    /// Releases every touch the control channel holds (Decision 2).
    /// Returns how many were released. Ends an open static edit as a
    /// release does, so the step commits.
    pub fn release_channel_touches(&self) -> Result<u32, VizError> {
        ffi_guard(|| {
            let mut inner = self.lock_inner();
            let held: Vec<AutomationTarget> = inner
                .touches
                .iter()
                .filter(|(_, x)| x.holders.has(TouchHolder::Channel))
                .map(|(t, _)| *t)
                .collect();
            for t in &held {
                self.release_from(&mut inner, *t, TouchHolder::Channel, None);
            }
            Ok(u32::try_from(held.len()).unwrap_or(u32::MAX))
        })
    }

    /// While playing: each target's heard value (surface_existing +
    /// surface_heard, Ruling 26 of plan 5e-1), in the units the mixer
    /// shows it in (dB for a fader or send, −1 to 1 for a pan, else
    /// normalised). Stopped: all None. An unknown target is None; more
    /// than 4096 targets is Err(Invalid).
    pub fn heard_values(
        &self,
        targets: Vec<AutomationTargetRow>,
    ) -> Result<Vec<Option<f64>>, VizError> {
        ffi_guard(|| {
            if targets.len() > MAX_HEARD_TARGETS {
                return Err(crate::events::bad(&format!(
                    "at most {MAX_HEARD_TARGETS} targets"
                )));
            }
            let mut inner = self.lock_inner();
            let Some(cached) = self.surface_existing(&mut inner) else {
                return Ok(vec![None; targets.len()]);
            };
            let inner: &Inner = &inner;
            Ok(targets
                .into_iter()
                .map(|row| {
                    let t = automation_target_of(row);
                    let known = !matches!(t, AutomationTarget::VelocityScale(_))
                        && core_model::automation::target_exists(inner.doc(), t);
                    known.then(|| shown(t, self.surface_heard(inner, t, Some(&cached))))
                })
                .collect())
        })
    }
}

/// Release fixes (plan release-fixes Task 6).
#[uniffi::export]
impl Session {
    /// The document's output paths in id order, for an audio track's
    /// output picker.
    pub fn output_paths(&self) -> Result<Vec<crate::mixer::OutputPathRow>, VizError> {
        ffi_guard(|| {
            let inner = self.lock_inner();
            Ok(inner
                .doc()
                .outputs()
                .values()
                .map(|p| crate::mixer::OutputPathRow {
                    id: p.id.0,
                    name: p.name.clone(),
                })
                .collect())
        })
    }
}

/// The most frames each side [`Session::zero_crossing`] looks (a second
/// at 48 kHz).
const MAX_CROSSING_RADIUS: u64 = 48_000;

/// Release fixes (plan release-fixes Task 7).
#[uniffi::export]
impl Session {
    /// The frame of `media` nearest `frame` where the channel-summed signal
    /// changes sign (s[k-1] and s[k] differ in sign, or s[k] == 0), within
    /// `radius` frames each side; ties go to the earlier frame. None found,
    /// or the media offline: `frame`. `frame` past the end clamps to the
    /// length. Unknown media, or a radius over 48_000: `VizError::Model`.
    /// Reads with CafReader as Normalize does.
    pub fn zero_crossing(&self, media: u64, frame: u64, radius: u64) -> Result<u64, VizError> {
        ffi_guard(|| {
            use core_model::ids::{AnyId, MediaId};
            if radius > MAX_CROSSING_RADIUS {
                return Err(crate::events::bad(&format!(
                    "the radius must be at most {MAX_CROSSING_RADIUS} frames"
                )));
            }
            let id = MediaId(media);
            // Under the lock: where the file is. The read is without it.
            let (file, frames, offline) = {
                let inner = self.lock_inner();
                let m = inner
                    .doc()
                    .media()
                    .get(&id)
                    .ok_or(core_model::ModelError::UnknownId(AnyId::Media(id)))?;
                (
                    inner.root(self.id).join(&m.path),
                    m.length_frames,
                    inner.offline.contains_key(&id),
                )
            };
            let frame = frame.min(frames);
            if offline {
                return Ok(frame);
            }
            // The reader the last snap opened, while the media and its path
            // still match; else open and replace it. A file gone since it
            // was checked keeps the frame, as offline.
            let cached = {
                let mut inner = self.lock_inner();
                match &inner.crossing_reader {
                    Some((m, p, r)) if *m == media && *p == file => Some(r.clone()),
                    _ => {
                        inner.crossing_reader = None;
                        None
                    }
                }
            };
            let r = match cached {
                Some(r) => r,
                None => {
                    #[cfg(test)]
                    tests::OPENS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Ok(r) = core_media::caf::CafReader::open(&file) else {
                        return Ok(frame);
                    };
                    let r = std::sync::Arc::new(r);
                    self.lock_inner().crossing_reader = Some((media, file, r.clone()));
                    r
                }
            };
            Ok(nearest_crossing(&r, frame, radius).unwrap_or(frame))
        })
    }
}

/// The frame nearest `frame` (within `radius` each side, the earlier on a
/// tie) where `r`'s channel sum is 0 or has the opposite sign of the frame
/// before; None when there is none or the read fails.
fn nearest_crossing(r: &core_media::caf::CafReader, frame: u64, radius: u64) -> Option<u64> {
    let ch = usize::from(r.info().channels.max(1));
    let last = r.info().frames.checked_sub(1)?;
    let lo = frame.saturating_sub(radius);
    let hi = frame.saturating_add(radius).min(last);
    if lo > hi {
        return None;
    }
    // From one frame before `lo`, for its sign.
    let from = lo.saturating_sub(1);
    let n = usize::try_from(hi - from + 1).ok()?;
    let mut buf = vec![0f32; n.checked_mul(ch)?];
    let got = r.read(from, &mut buf, &mut Vec::new()).ok()?;
    let sums: Vec<f32> = buf
        .chunks_exact(ch)
        .take(got)
        .map(|c| c.iter().sum())
        .collect();
    let at = |k: u64| {
        k.checked_sub(from)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| sums.get(i).copied())
    };
    let crossing = |k: u64| {
        let Some(s) = at(k) else {
            return false;
        };
        if s == 0.0 {
            return true;
        }
        k.checked_sub(1)
            .and_then(at)
            .is_some_and(|p| p != 0.0 && (p < 0.0) != (s < 0.0) && !p.is_nan() && !s.is_nan())
    };
    (0..=radius).find_map(|d| {
        let before = frame.checked_sub(d).filter(|k| *k >= lo && crossing(*k));
        before.or_else(|| frame.checked_add(d).filter(|k| *k <= hi && crossing(*k)))
    })
}

/// `sound`'s name in `destination.set_sound` ("piano" … "drums").
fn sound_name(sound: crate::builtin_sound::BuiltinSound) -> &'static str {
    use crate::builtin_sound::BuiltinSound;
    match sound {
        BuiltinSound::Piano => "piano",
        BuiltinSound::Bass => "bass",
        BuiltinSound::Pad => "pad",
        BuiltinSound::Lead => "lead",
        BuiltinSound::Drums => "drums",
    }
}

/// Release fixes (plan release-fixes Task 8).
#[uniffi::export]
impl Session {
    /// Sets Built-in Synth destination `dest`'s sound: one
    /// `RoutingCmd::EditDestination` giving its kind the sound's channel and
    /// `default_patch = Some(Patch { program, bank: None })`, one undo step
    /// "Set Built-in Synth Sound". Every track that plays it changes
    /// (Decision 3). Another destination: `Model` "Only a Built-in Synth
    /// has these sounds."; an unknown one: `Model` (unknown ID).
    pub fn set_builtin_sound(
        &self,
        dest: u64,
        sound: crate::builtin_sound::BuiltinSound,
    ) -> Result<(), VizError> {
        ffi_guard(|| {
            let mut inner = self.lock_inner();
            if inner.edit_label.is_some() || inner.history.in_transaction() {
                return Err(super::edit_open_busy());
            }
            // Built through the table Co-Producer's preview builds
            // through (gap slice spec §5.2).
            let id = "destination.set_sound";
            let dest = i64::try_from(dest).map_err(|_| VizError::Model {
                message: format!("{id}: `dest` is out of range"),
            })?;
            let args = [
                ("dest".to_string(), ArgValue::Int(dest)),
                (
                    "sound".to_string(),
                    ArgValue::Text(sound_name(sound).into()),
                ),
            ];
            let host = super::co_producer_mixer::LiveLookup(self.id);
            let cmds = crate::translate::translate(inner.doc(), id, &args, &host)?;
            let label = crate::translate::step_label(inner.doc(), id, &cmds);
            inner.history.begin(label)?;
            for cmd in &cmds {
                if let Err(e) = inner
                    .history
                    .execute(cmd, &core_model::selection::ViewFilter::default())
                {
                    inner.history.abort()?;
                    return Err(e.into());
                }
            }
            inner.history.commit()?;
            inner.version += 1;
            inner.reload_host(self.id);
            self.mark(&mut inner);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{ImportTargetRow, JobStateRow, Session};
    use core_media::caf::{CafWriter, WriteMode};
    use core_model::format::BitDepth;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// How many times a snap opened a file (test-only).
    pub(super) static OPENS: AtomicUsize = AtomicUsize::new(0);

    /// A mono CAF of 4800 frames: +1 before `flip`, -1 from it.
    fn step(path: &std::path::Path, flip: u64) {
        let mut w =
            CafWriter::create(path, 48_000, 1, BitDepth::Float32, WriteMode::Normal).unwrap();
        let data: Vec<f32> = (0..4800u64)
            .map(|k| if k < flip { 1.0 } else { -1.0 })
            .collect();
        w.write(&data).unwrap();
        w.finish().unwrap();
    }

    /// A trim drag snaps again and again on one file: it opens once.
    #[test]
    fn repeated_snaps_open_the_file_once() {
        // The session publishes the process's surface claims.
        let _g = crate::surfaces::CLAIMS_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::host::force_offline();
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.caf");
        step(&src, 100);
        let s = Session::new_demo().unwrap();
        let seq = s.snapshot().unwrap().sequences[0].id;
        let job = s
            .import_audio(
                vec![src.display().to_string()],
                Some(ImportTargetRow {
                    seq,
                    lane: None,
                    tick: 0,
                }),
            )
            .unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while s.job(job).unwrap().state == JobStateRow::Running {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        let media = s.media().unwrap().last().unwrap().id;
        let before = OPENS.load(Ordering::SeqCst);
        for _ in 0..50 {
            assert_eq!(s.zero_crossing(media, 250, 1000).unwrap(), 100);
        }
        assert_eq!(OPENS.load(Ordering::SeqCst) - before, 1);
        s.close().unwrap();
    }
}
