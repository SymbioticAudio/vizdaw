//! Locked and hidden tracks while something records or automation is
//! written, kept out of `session.rs`: that file gains only `mod locked;`
//! and one-line hooks. The lock itself is `core_model::lock`; what is here
//! keeps a recording from ever meeting it.

use super::{Inner, Session};
use crate::error::VizError;
use core_model::automation::AutomationTarget;
use core_model::command::{AutomationWrite, Command};
use core_model::document::Document;
use core_model::ids::{LaneId, SeqId};
use core_model::lock::blocks_automation;

impl Inner {
    /// `Busy` when `cmd` hides or locks a track that is being recorded:
    /// its take could not land. From Record until the take is in, also
    /// while it is finishing or waits for an open edit to end.
    pub(super) fn check_recording_lanes(&self, cmd: &Command) -> Result<(), VizError> {
        let Some((seq, lanes)) = crate::edit::hides_or_locks_cmd(cmd) else {
            return Ok(());
        };
        for lane in lanes {
            if self.recording_lanes.contains(&(seq, *lane)) {
                // A track that went has nothing to record onto.
                if let Ok(l) = self.doc().lane(seq, *lane) {
                    return Err(VizError::Busy {
                        message: format!("{} is being recorded. Stop first.", l.name),
                    });
                }
            }
        }
        Ok(())
    }

    /// `Busy` when the Undo (or Redo) that would restore `next` would lock
    /// a track that is being recorded.
    pub(super) fn check_step_lanes(&self, next: &Document, undo: bool) -> Result<(), VizError> {
        match locks_one(next, &self.recording_lanes) {
            Some(name) => Err(VizError::Busy {
                message: format!(
                    "Stop recording first. {} would lock {name}.",
                    if undo { "Undo" } else { "Redo" }
                ),
            }),
            None => Ok(()),
        }
    }

    /// The locked track that keeps automation of `t` from being written in
    /// the pass that writes now, by name.
    pub(super) fn write_blocked(&self, t: AutomationTarget) -> Option<String> {
        blocks_automation(self.doc(), self.writing.as_ref()?.seq, t)
    }

    /// Says that track `name` is locked and its automation was left out:
    /// once per pass.
    pub(super) fn say_locked(&mut self, name: String) {
        if !self.locked_said.contains(&name) {
            self.news
                .problems
                .push(format!("{name} is locked. Its automation was not written."));
            self.locked_said.insert(name);
        }
    }

    /// Says which control was written on a hidden track, once the pass is
    /// over and all of it has landed: one line, however many there were.
    pub(super) fn say_hidden_written(&mut self) {
        let over = self.writing.is_none()
            && self.restart_writing.is_none()
            && self.recording.is_none()
            && !self.finishing
            && self.pending_pass.is_none()
            && self.pending_automation.is_empty();
        if !over {
            return;
        }
        let written = std::mem::take(&mut self.hidden_written);
        let Some((control, track)) = written.first() else {
            return;
        };
        let more = match written.len() - 1 {
            0 => String::new(),
            1 => ", and 1 more control on a hidden track".to_string(),
            n => format!(", and {n} more controls on hidden tracks"),
        };
        self.news.problems.push(format!(
            "{control} was written on the hidden track {track}{more}."
        ));
    }
}

/// The first of `lanes` that is locked in `doc`, by name.
fn locks_one(doc: &Document, lanes: &[(SeqId, LaneId)]) -> Option<String> {
    lanes
        .iter()
        .filter_map(|(s, l)| doc.lane(*s, *l).ok())
        .find(|l| l.locked)
        .map(|l| l.name.clone())
}

impl Session {
    /// Keeps which hidden tracks a landing of `writes` changed since
    /// `before`, for [`Inner::say_hidden_written`].
    pub(super) fn note_hidden_written(
        &self,
        inner: &mut Inner,
        before: &Document,
        writes: &[AutomationWrite],
    ) {
        for x in crate::automation::hidden_written(self.id, before, inner.doc(), writes) {
            if !inner.hidden_written.contains(&x) {
                inner.hidden_written.push(x);
            }
        }
    }

    /// A hand moved `t` on a strip that writes, and a lock keeps it from
    /// being written: said once per pass.
    pub(super) fn say_if_blocked(&self, inner: &mut Inner, t: AutomationTarget) {
        if self.strip_write_mode(inner, t).is_some()
            && let Some(name) = inner.write_blocked(t)
        {
            inner.say_locked(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::locks_one;
    use core_engine::fixtures::Builder;
    use core_model::command::{Command, LaneCmd};

    /// The history lets nobody undo past a recording's start, so no undo
    /// reaches such a version today: the rule is checked here.
    #[test]
    fn a_version_that_locks_a_recording_track_is_found() {
        let mut b = Builder::new();
        let (seq, bass) = b.sequence("S", "Bass", None).unwrap();
        let keys = b.lane(seq, "Keys", None).unwrap();
        b.run(Command::Lane(LaneCmd::SetLocked {
            seq,
            lanes: vec![bass],
            locked: true,
        }))
        .unwrap();
        let doc = b.finish();
        assert_eq!(locks_one(&doc, &[(seq, keys)]), None);
        assert_eq!(
            locks_one(&doc, &[(seq, keys), (seq, bass)]).as_deref(),
            Some("Bass")
        );
        assert_eq!(locks_one(&doc, &[]), None);
    }
}
