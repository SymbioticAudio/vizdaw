//! The looper commands that change the song (looper plan Task 10), by their
//! registry names, for the app and for Co-Producer.

use super::Session;
use super::co_producer_mixer::LiveLookup;
use crate::error::VizError;
use crate::guard::ffi_guard;
use crate::snapshot::DocSnapshot;
use crate::translate::args::model;
use crate::translate::looper::{change, routable_strip};
use core_control::registry::ArgValue;
use core_model::command::{Command, LoopChange, LooperCmd};
use core_model::document::Document;
use core_model::ids::PluginInstanceId;
use core_model::looper::is_looper;
use core_model::mixer::Output;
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

    /// A bus named `name` (trimmed; blank refused), and loop `loop_` (0 is
    /// Loop 1) of looper `slot` sent to it: one undo step "New Bus". Refused
    /// for a looper on Master; a refusal leaves no bus and no step. `Busy`
    /// while an edit is open.
    pub fn new_bus_for_loop(
        &self,
        slot: u64,
        loop_: u8,
        name: String,
    ) -> Result<DocSnapshot, VizError> {
        let slot = PluginInstanceId(slot);
        let check = |doc: &Document| {
            let held = doc.plugin_slot(slot).filter(|p| is_looper(&p.plugin));
            if held.is_none() {
                return Err(model("The slot has no looper."));
            }
            if loop_ > 1 {
                return Err(model("The loop must be 1 or 2."));
            }
            routable_strip(doc, slot).map(|_| ())
        };
        self.new_bus_with(name, check, |bus| {
            Command::Looper(LooperCmd::Set {
                slot,
                loop_,
                change: LoopChange::Output(Some(Output::Bus(bus))),
            })
        })
    }
}
