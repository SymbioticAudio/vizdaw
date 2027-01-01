//! Torn-off editor windows (spec §3.7; Swift `M/EditorModel+Windows.swift`,
//! `M/EditorTypes.swift:157-169`): each a detail editor of its own, saved
//! in the layout under `windows`. Decoding is tolerant entry by entry, and
//! at most [`MAX_WINDOWS`] are kept.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use vizdaw_ffi::snapshot::DocSnapshot;

use super::detail::{DetailEditorKind, DetailState, EditorTarget};
use super::layout::{EditorLayout, field};
use crate::DocumentModel;

/// A torn-off window's ID: the decimal is what the control channel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TornId(pub u64);

impl fmt::Display for TornId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A torn-off editor window (`M/EditorTypes.swift:157-169`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TornWindow {
    pub id: TornId,
    pub detail: DetailState,
    /// `[x, y, width, height]` in GPUI screen points, origin top left
    /// (Ruling 4), once known. Swift omits a nil frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<[f64; 4]>,
}

/// Where a detail editor is: the bottom pane, or a torn-off window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DetailSlot {
    Pane,
    Window(TornId),
}

/// What every slot shows: its editor and target.
pub type SlotStates = BTreeMap<DetailSlot, (DetailEditorKind, EditorTarget)>;

/// The most saved windows a project opens (Ruling 5).
pub const MAX_WINDOWS: usize = 16;

/// Open in Window with nothing to show (Ruling 6; Swift's `tearOff`
/// returned nil silently, `M/EditorModel+Windows.swift:36`).
pub const NOTHING_TO_TEAR_OFF: &str = "Open an editor or select a track first.";

/// The largest width or height a saved frame keeps.
const MAX_FRAME_SIZE: f64 = 100_000.;

/// An editor window's title, "Piano Roll — Untitled"
/// (`S/EditorWindows.swift:90`).
pub fn window_title(kind: DetailEditorKind, project: &str) -> String {
    format!("{} \u{2014} {project}", kind.title())
}

/// A usable frame: four finite numbers, width and height within
/// `1..=100_000` (`M/WindowLayout.swift:213`'s rule plus the size).
fn frame_ok(f: &[f64; 4]) -> bool {
    f.iter().all(|x| x.is_finite()) && f[2..].iter().all(|s| (1.0..=MAX_FRAME_SIZE).contains(s))
}

/// `v` as a usable frame, else `None`.
pub fn sane_frame(v: &Value) -> Option<[f64; 4]> {
    <[f64; 4]>::deserialize(v).ok().filter(frame_ok)
}

/// The saved windows in `v`: anything but an array is none; an entry that
/// fails to decode, or repeats an ID already seen, is dropped; the first
/// [`MAX_WINDOWS`] are kept; a malformed frame is none.
pub(super) fn decode_windows(v: &Value) -> Vec<TornWindow> {
    let Some(entries) = v.as_array() else {
        return vec![];
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for e in entries {
        if out.len() == MAX_WINDOWS {
            break;
        }
        let Some(obj) = e.as_object() else { continue };
        let Some(id) = obj.get("id").and_then(|v| TornId::deserialize(v).ok()) else {
            continue;
        };
        let Some(detail) = field::<Option<DetailState>>(obj, "detail", None) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let frame = obj.get("frame").and_then(sane_frame);
        out.push(TornWindow { id, detail, frame });
    }
    out
}

/// `t`'s sequence or track is gone from `s`.
pub(super) fn target_gone(s: &DocSnapshot, t: &EditorTarget) -> bool {
    let seq_gone = !s.sequences.iter().any(|q| q.id == t.seq());
    seq_gone || t.lane().is_some_and(|lane| !lane_alive(s, t.seq(), lane))
}

fn lane_alive(s: &DocSnapshot, seq: u64, lane: u64) -> bool {
    s.lane_revs.iter().any(|r| r.seq == seq && r.lane == lane)
}

/// The piano roll's shown tracks that are gone from `s` leave `d`
/// silently (none left is none; as Swift, an empty list becomes the
/// default set too).
pub(super) fn clean_lanes(s: &DocSnapshot, d: &mut DetailState) {
    let Some(extra) = d.lanes() else { return };
    let seq = d.target.seq();
    let kept: Vec<u64> = extra
        .iter()
        .copied()
        .filter(|&l| lane_alive(s, seq, l))
        .collect();
    if kept.is_empty() || kept.len() != extra.len() {
        d.set_lanes((!kept.is_empty()).then_some(kept));
    }
}

/// Drops the windows whose sequence or track is gone; cleans the shown
/// tracks of the rest (`M/EditorModel+Windows.swift:93-129`).
pub(super) fn prune_windows(windows: &mut Vec<TornWindow>, s: &DocSnapshot) {
    windows.retain(|w| !target_gone(s, &w.detail.target));
    for w in windows {
        clean_lanes(s, &mut w.detail);
    }
}

/// The detail's keys a torn-off copy keeps: the piano roll's shown tracks
/// and the Strip Chart's rows, never the list filter
/// (`M/EditorModel+Windows.swift:40-43`).
fn copied_extra(pane: Option<&DetailState>) -> Map<String, Value> {
    let mut d = DetailState::new(
        DetailEditorKind::PianoRoll,
        EditorTarget::Sequence { seq: 0 },
    );
    if let Some(p) = pane {
        d.set_lanes(p.lanes());
        d.set_strip_rows(p.strip_rows());
        d.set_strip_rows_lane(p.strip_rows_lane());
    }
    d.extra
}

impl DocumentModel {
    /// The torn-off windows, in the order they were opened.
    pub fn editor_windows(&self) -> &[TornWindow] {
        &self.layout().windows
    }

    pub fn editor_window(&self, id: TornId) -> Option<&TornWindow> {
        self.editor_windows().iter().find(|w| w.id == id)
    }

    /// `slot`'s detail: the pane's, or the window's (`None` for a closed
    /// window).
    pub fn detail_in(&self, slot: DetailSlot) -> Option<&DetailState> {
        match slot {
            DetailSlot::Pane => self.layout().detail.as_ref(),
            DetailSlot::Window(id) => self.editor_window(id).map(|w| &w.detail),
        }
    }

    /// Changes `slot`'s detail; nothing happens for a missing slot.
    pub(crate) fn update_detail_in(&mut self, slot: DetailSlot, f: impl FnOnce(&mut DetailState)) {
        self.editor.update_layout(|l| {
            let d = match slot {
                DetailSlot::Pane => l.detail.as_mut(),
                DetailSlot::Window(id) => l
                    .windows
                    .iter_mut()
                    .find(|w| w.id == id)
                    .map(|w| &mut w.detail),
            };
            if let Some(d) = d {
                f(d);
            }
        });
    }

    /// What each slot shows: the pane (when it has a detail) and every
    /// window.
    pub fn slot_states(&self) -> SlotStates {
        let l = self.layout();
        let pane = l
            .detail
            .as_ref()
            .map(|d| (DetailSlot::Pane, (d.kind, d.target)));
        let windows = l
            .windows
            .iter()
            .map(|w| (DetailSlot::Window(w.id), (w.detail.kind, w.detail.target)));
        pane.into_iter().chain(windows).collect()
    }

    /// A new window's ID: one more than the largest the layout holds or
    /// has held this session (1 at first), so a closed window's ID is
    /// never reused; past `u64::MAX` (only a hostile `ui.json`), the
    /// smallest free one.
    fn next_torn_id(&self) -> TornId {
        let ids: BTreeSet<u64> = self.editor_windows().iter().map(|w| w.id.0).collect();
        let max = ids
            .last()
            .copied()
            .unwrap_or(0)
            .max(self.editor.torn_high_water);
        let next = max
            .checked_add(1)
            .unwrap_or_else(|| (1..).find(|i| !ids.contains(i)).unwrap_or(0));
        TornId(next)
    }

    /// Appends a window showing `detail`; it becomes the last-used editor.
    fn push_window(&mut self, detail: DetailState) -> TornId {
        let before = self.slot_states();
        let id = self.next_torn_id();
        let kind = detail.kind;
        self.editor.update_layout(|l| {
            l.windows.push(TornWindow {
                id,
                detail,
                frame: None,
            });
            if kind.is_remembered() {
                l.last_kind = kind;
            }
        });
        self.slots_changed(before);
        id
    }

    /// A new window with `kind` on the pane's target, else the
    /// selection's; `None` when there is nothing to show
    /// (`M/EditorModel+Windows.swift:35-49`). A Drum Grid prepares the
    /// track first.
    pub fn tear_off(&mut self, kind: DetailEditorKind) -> Option<TornId> {
        let open = self.layout().detail.as_ref().map(|d| d.target);
        let target = match kind {
            DetailEditorKind::StepEditor => self.step_editor_target(open),
            _ => open.or_else(|| self.detail_target()),
        }?;
        let target = self.prepared_target(kind, target);
        let mut detail = DetailState::new(kind, target);
        detail.extra = copied_extra(self.layout().detail.as_ref());
        Some(self.push_window(detail))
    }

    /// ⌥⌘1–⌥⌘4 from window `from`: a new window with `kind` on a copy of
    /// that window's detail; `None` when `from` is gone
    /// (`M/EditorModel+Windows.swift:54-64`).
    pub fn tear_off_from(&mut self, from: TornId, kind: DetailEditorKind) -> Option<TornId> {
        let mut detail = self.editor_window(from)?.detail.clone();
        detail.kind = kind;
        detail.target = self.prepared_target(kind, detail.target);
        Some(self.push_window(detail))
    }

    pub fn close_window(&mut self, id: TornId) {
        if self.editor_window(id).is_none() {
            return;
        }
        let before = self.slot_states();
        self.editor
            .update_layout(|l| l.windows.retain(|w| w.id != id));
        self.slots_changed(before);
    }

    /// Window `id` is at `frame`; an unchanged or unusable frame writes
    /// nothing (`M/EditorModel+Windows.swift:70-74`). No slot changes.
    pub fn set_window_frame(&mut self, id: TornId, frame: [f64; 4]) {
        let Some(w) = self.editor_window(id) else {
            return;
        };
        if !frame_ok(&frame) || w.frame == Some(frame) {
            return;
        }
        self.editor.update_layout(|l| {
            if let Some(w) = l.windows.iter_mut().find(|w| w.id == id) {
                w.frame = Some(frame);
            }
        });
    }

    /// Window `id` shows `target`; a Drum Grid prepares its track first
    /// (`M/EditorModel+Windows.swift:77-81`).
    pub fn set_window_target(&mut self, id: TornId, target: EditorTarget) {
        let Some(w) = self.editor_window(id) else {
            return;
        };
        let target = self.prepared_target(w.detail.kind, target);
        self.change_window(id, |l, i| l.windows[i].detail.target = target);
    }

    /// Window `id` shows `kind`, the last-used editor now; a Drum Grid
    /// prepares its track first (`M/EditorModel+Windows.swift:83-90`).
    pub fn set_window_kind(&mut self, id: TornId, kind: DetailEditorKind) {
        let Some(w) = self.editor_window(id) else {
            return;
        };
        let was = w.detail.target;
        let target = self.prepared_target(kind, was);
        self.change_window(id, |l, i| {
            l.windows[i].detail.kind = kind;
            l.windows[i].detail.target = target;
            if kind.is_remembered() {
                l.last_kind = kind;
            }
        });
    }

    /// What editor `kind` opened on `target` shows: the Step Editor a
    /// pattern of that track. A Drum Grid prepares the track first.
    pub(crate) fn prepared_target(
        &mut self,
        kind: DetailEditorKind,
        target: EditorTarget,
    ) -> EditorTarget {
        match kind {
            DetailEditorKind::DrumGrid => {
                self.prepare_drum_grid(target);
                target
            }
            DetailEditorKind::StepEditor => self.step_target(target),
            _ => target,
        }
    }

    /// Changes the layout at window `id`'s index, if it is still there
    /// (preparing a Drum Grid's track may have pruned it), then the slots
    /// follow.
    fn change_window(&mut self, id: TornId, f: impl FnOnce(&mut EditorLayout, usize)) {
        let Some(i) = self.editor_windows().iter().position(|w| w.id == id) else {
            return;
        };
        let before = self.slot_states();
        self.editor.update_layout(|l| f(l, i));
        self.slots_changed(before);
    }
}
