//! The real run of a translated Co-Producer command (gap slice spec §5.2,
//! §12 C2), kept out of `session.rs`: that file gains only
//! `mod translated;`. The commands come from the table the preview
//! builds through ([`crate::translate`]), so what the composer says yes
//! to is what runs.

use super::co_producer_mixer::LiveLookup;
use super::{
    RECORDING_LOOP, RECORDING_TEMPO, Session, busy_while_recording, edit_open_busy, records_busy,
};
use crate::co_producer::PlannedRow;
use crate::control::ControlArg;
use crate::error::VizError;
use crate::guard::ffi_guard;
use crate::host;
use crate::snapshot::DocSnapshot;
use crate::translate;
use core_control::registry::{self, GROUP_IDS, MIXER_IDS};
use core_model::command::Command;
use core_model::diff::shown_name;
use core_model::selection::ViewFilter;

fn bad(message: impl Into<String>) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

/// `Busy` while `inner` records, finishes a pass or has one to apply,
/// for the commands that wait for Stop: a tempo or meter insert (slice
/// s88 final review I1), a loop range (slice s88), and an arm, input,
/// take or output change (Ruling 18), as `Session::edit` and
/// `Session::run_chore` refuse them.
fn recording_refusal(id: &str, cmds: &[Command], inner: &super::Inner) -> Result<(), VizError> {
    if matches!(id, "transport.insert_tempo" | "transport.insert_meter") {
        busy_while_recording(inner, RECORDING_TEMPO)?;
    }
    if cmds.iter().any(crate::edit::sets_loop_range_cmd) {
        busy_while_recording(inner, RECORDING_LOOP)?;
    }
    if cmds.iter().any(crate::edit::waits_for_recording_cmd) {
        records_busy(inner)?;
    }
    Ok(())
}

/// Co-Producer's translated commands (gap slice Task 2).
#[uniffi::export]
impl Session {
    /// Runs one of the translator table's commands
    /// ([`translate::TABLE`]) as one undo step named by
    /// [`translate::step_label`], built by [`translate::translate`] as the
    /// preview built it: `args` are validated by the registry and checked
    /// again; a refusal changes nothing; nothing to do changes nothing.
    /// Inside a Co-Producer call the step is Co-Producer's, and joins the
    /// request's. A mixer or group edit runs as [`Session::run_mixer`]
    /// runs it. `Model` for an id the table does not hold; `Busy` while
    /// an edit is open, and for a command that waits for Stop while
    /// recording.
    pub fn run_translated(
        &self,
        id: String,
        args: Vec<ControlArg>,
    ) -> Result<DocSnapshot, VizError> {
        ffi_guard(|| {
            let Some(entry) = translate::entry(&id) else {
                let shown: String = id.chars().take(64).collect();
                return Err(bad(format!(
                    "{} is not a command Co-Producer translates.",
                    shown_name(&shown)
                )));
            };
            let args = crate::co_producer::validated(&id, &args)?;
            // Plug-ins the edit removes are captured, and a parameter
            // reaches the running plug-in first, as the mixer's own path
            // does.
            if MIXER_IDS.contains(&entry.id) || GROUP_IDS.contains(&entry.id) {
                let title = registry::find(entry.id)
                    .map(|spec| spec.title)
                    .ok_or_else(|| bad(format!("{id} is not a mixer command.")))?;
                return self.run_mixer_edit(entry.id, title, &args);
            }
            let host = LiveLookup(self.id);
            // Running plug-ins the edit removes are captured first, so
            // Undo restores their state.
            let next = {
                let inner = self.lock_inner();
                if inner.edit_label.is_some() || inner.history.in_transaction() {
                    return Err(edit_open_busy());
                }
                let cmds = translate::translate(inner.doc(), entry.id, &args, &host)?;
                recording_refusal(entry.id, &cmds, &inner)?;
                let mut next = inner.doc().clone();
                for c in &cmds {
                    if let Ok(n) = core_model::command::apply(&next, c) {
                        next = n.doc;
                    }
                }
                next
            };
            self.capture_removed(&next)?;
            let mut inner = self.lock_inner();
            if inner.edit_label.is_some() || inner.history.in_transaction() {
                return Err(edit_open_busy());
            }
            // Built again under the lock the step runs under.
            let cmds = translate::translate(inner.doc(), entry.id, &args, &host)?;
            recording_refusal(entry.id, &cmds, &inner)?;
            if cmds.is_empty() {
                return inner.snapshot_with(Vec::new());
            }
            let before = inner.doc().clone();
            let label = translate::step_label(&before, entry.id, &cmds);
            let filter = ViewFilter::default();
            let h = &mut inner.history;
            if entry.arm_eq {
                // Plan 8d Ruling 1: new strips get the EQ, as the preview
                // armed its clone.
                crate::bundled::arm(h);
            }
            h.begin(label)?;
            let mut notes = Vec::new();
            for c in &cmds {
                // A region goes only on a track of its kind (slice s88
                // Task 14a), as the preview refuses it.
                let ran = crate::tracks::check_placement(h.doc(), c)
                    .and_then(|()| h.execute(c, &filter).map_err(VizError::from));
                match ran {
                    Ok(r) => notes.extend(r.warnings),
                    Err(e) => {
                        let _ = h.abort();
                        return Err(e);
                    }
                }
            }
            h.commit()?;
            inner.version += 1;
            if cmds.iter().any(crate::edit::retries_input_cmd) {
                host::clear_input_failure_of(self.id);
            }
            inner.reload_host(self.id);
            self.mark(&mut inner);
            self.release_vanished(&mut inner);
            self.resync_plugin_automation(&mut inner, Some(&before));
            self.send_mix_changes(&mut inner, &before);
            inner.snapshot_with(notes)
        })
    }
}

impl Session {
    /// Makes this untitled session's media package now
    /// ([`crate::media::make_scratch_root`]), so a Co-Producer copy of a
    /// song with media has somewhere to read it from (the fixture song,
    /// [`crate::co_producer_fixture`]).
    pub(crate) fn make_scratch_root(&self) -> Result<(), VizError> {
        crate::media::make_scratch_root(self.id).map(|_| ())
    }

    /// The document `plan` would leave, as `debug_document_json` writes
    /// it: the preview's clone after the plan (gap slice Task 2, the
    /// parity harness). Changes nothing and makes no token.
    #[doc(hidden)]
    pub fn debug_preview_document_json(&self, plan: Vec<PlannedRow>) -> Result<String, VizError> {
        ffi_guard(|| {
            let plan = crate::co_producer::plan_of(&plan)?;
            let host = LiveLookup(self.id);
            let inner = self.lock_inner();
            let (_, doc) = crate::co_producer::preview_document(
                &inner.history,
                inner.path.as_deref(),
                &plan,
                &host,
            )?;
            Ok(core_model::file::to_json(&doc).unwrap_or_default())
        })
    }
}
