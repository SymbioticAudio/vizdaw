//! Locked and hidden tracks while something records or automation is
//! written, kept out of `session.rs`: that file gains only `mod locked;`
//! and one-line hooks. The lock itself is `core_model::lock`; what is here
//! keeps a recording from ever meeting it.

use super::{Inner, Session};
use crate::error::VizError;
use core_model::automation::AutomationTarget;
use core_model::command::{Command, RecordPass};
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
    /// A hand moved `t` on a strip that writes, and a lock keeps it from
    /// being written: said once per pass.
    pub(super) fn say_if_blocked(&self, inner: &mut Inner, t: AutomationTarget) {
        if self.strip_write_mode(inner, t).is_some()
            && let Some(name) = inner.write_blocked(t)
        {
            inner.say_locked(name);
        }
    }

    /// A finished recording's pass without the automation a track locked
    /// meanwhile keeps from being written: the model would refuse the take
    /// with it. `None` when nothing is left.
    pub(super) fn without_blocked(
        &self,
        inner: &mut Inner,
        mut pass: RecordPass,
    ) -> Option<RecordPass> {
        if pass.automation.is_empty() {
            return Some(pass);
        }
        pass.automation = self.drop_gone(inner, std::mem::take(&mut pass.automation));
        let left = !(pass.automation.is_empty() && pass.lanes.is_empty() && pass.media.is_empty());
        left.then_some(pass)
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
