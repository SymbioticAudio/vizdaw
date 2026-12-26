//! A press in a ruler's loop band: the arrangement's, the Piano Roll's,
//! the Drum Grid's and the Strip Chart's rulers share it, so the loop is
//! drawn, moved and set the same way in each.

use vizdaw_ffi::events::MeterEntryRow;
use vizdaw_ffi::selection::TickRange;

use super::{LoopBrace, LoopGrab, TimeAxis};
use crate::document::DocumentModel;
use crate::editor::Snap;

/// What a press in the loop band found: the drag edits that sequence only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopPress {
    seq: u64,
    grab: LoopGrab,
    /// The brace shown at the press.
    shown: Option<TickRange>,
}

impl LoopPress {
    /// The press at `(x, y)` of `seq`'s ruler (y = 0 is its top); `None`
    /// above the band.
    pub fn at(doc: &DocumentModel, seq: u64, x: f32, y: f32, axis: &TimeAxis) -> Option<Self> {
        (y >= LoopBrace::BAND_TOP).then(|| {
            let shown = doc.loop_brace(seq).map(|(r, _)| r);
            LoopPress {
                seq,
                grab: LoopBrace::grab(shown, x, axis),
                shown,
            }
        })
    }

    /// The range the drag from tick `anchor` to `x` makes; `None` while
    /// empty.
    pub fn range(
        &self,
        anchor: i64,
        x: f32,
        axis: &TimeAxis,
        snap: &Snap,
        meter: &[MeterEntryRow],
    ) -> Option<TickRange> {
        LoopBrace::dragged(self.grab, self.shown, anchor, x, axis, snap, meter)
    }

    /// The drag ends on `range`, in a ruler showing sequence `now`: one
    /// undo step, and a new brace turns Loop on. Nothing when the ruler
    /// shows another sequence since the press.
    pub fn set(&self, doc: &mut DocumentModel, now: Option<u64>, range: TickRange) {
        if now != Some(self.seq) {
            return;
        }
        if self.grab == LoopGrab::New {
            doc.set_loop_range_and_loop(self.seq, range);
        } else {
            doc.set_loop_range(self.seq, Some(range));
        }
    }
}
