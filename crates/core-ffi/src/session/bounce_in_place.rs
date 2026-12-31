//! Bounce in Place in a session: whether it can run now, and what it would
//! do ([`crate::bounce_in_place`]).

use super::{Inner, Session, VizError, edit_open_busy, ffi_guard, mixer, plugins, recording_busy};
use crate::bounce::{bounce_settings, tail_frames};
use crate::bounce_in_place::{Gone, InPlaceCheckRow, InPlaceRequestRow, check, refused};
use crate::jobs::JobKindRow;
use core_host::SlotState;
use core_model::ids::PluginInstanceId;
use std::collections::BTreeSet;

impl Inner {
    /// Why no Bounce in Place may start now, whatever is chosen.
    fn in_place_waits(&self) -> Result<(), VizError> {
        if self.recording.is_some() || self.finishing || self.pending_pass.is_some() {
            return Err(recording_busy());
        }
        if self.history.in_transaction() {
            return Err(edit_open_busy());
        }
        if self.jobs.pending(&[JobKindRow::Bounce]) {
            return Err(VizError::Busy {
                message: "A bounce is running.".into(),
            });
        }
        self.media_jobs_idle()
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
                slots: &self.failed_plugins(&inner)?,
                media: &inner.offline,
            };
            let rate = inner.doc().settings().format.sample_rate;
            let tail_cap = tail_frames(bounce_settings().tail_cap_ms, rate);
            check(inner.doc(), &r, &gone, tail_cap)
        })
    }
}

impl Session {
    /// The song's plug-ins that could not load, for [`Gone`].
    fn failed_plugins(&self, inner: &Inner) -> Result<BTreeSet<PluginInstanceId>, VizError> {
        let slots = mixer::slot_ids(inner.doc());
        plugins::with(self.id, |p| {
            let Some(p) = p else { return BTreeSet::new() };
            let failed = |id: &PluginInstanceId| matches!(p.state(*id), Some(SlotState::Failed(_)));
            slots.into_iter().filter(failed).collect()
        })
    }
}
