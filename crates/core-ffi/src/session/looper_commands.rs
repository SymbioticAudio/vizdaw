//! The looper commands that change the song (looper plan Task 10), by their
//! registry names, for the app and for Co-Producer.

use super::Session;
use super::co_producer_mixer::LiveLookup;
use crate::error::VizError;
use crate::guard::ffi_guard;
use crate::snapshot::DocSnapshot;
use crate::translate::looper::change;
use core_control::registry::ArgValue;
use core_model::command::Command;
use std::time::Instant;

impl Session {
    /// Runs looper command `id`, a change to the song, with every argument
    /// given: one undo step, or part of the open edit.
    pub fn looper_change(
        &self,
        id: &str,
        args: &[(String, ArgValue)],
    ) -> Result<DocSnapshot, VizError> {
        ffi_guard(|| {
            if matches!(id, "looper.undo_layer" | "looper.redo_layer") {
                // A layer that ended a moment ago counts.
                self.settle_loops(Instant::now() + crate::record::FINISH_WAIT)?;
            }
            let cmds = change(self.lock_inner().doc(), id, args, &LiveLookup(self.id))?;
            for cmd in cmds {
                if let Command::Looper(cmd) = cmd {
                    return self.looper_edit(cmd);
                }
            }
            self.lock_inner().snapshot()
        })
    }
}
