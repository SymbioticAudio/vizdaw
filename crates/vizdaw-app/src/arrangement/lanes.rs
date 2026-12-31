//! The arrange window's automation lanes, the model (Rulings L1, L2, R2).
//! Each track can open lanes under its row. A lane row is as tall as a
//! track row until its header's lower edge is dragged, and the window's
//! rows become a list of display rows: each
//! track followed by its open lanes. A lane shows and edits the automation
//! of one target in the track's own lane, in the active take, with the
//! Arrow, Pencil and Eraser. Each edit is one undo step. No GPUI.

mod tempo;

use std::collections::{BTreeMap, BTreeSet};

use core_model::automation::{fader_norm, pan_norm};
use vizdaw_ffi::automation::AutomationModeRow;
use vizdaw_ffi::blocks::BlockKind;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow, EventKindRow, EventRow, SegmentShapeRow,
};
use vizdaw_ffi::mixer::{DestRow, StripKindRow, StripRow, VcaRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::strip::{LineOpRow, LineRow, LineShapeRow};

use super::{
    ArrangeCursor, ArrangementFrame, ArrangementHit, Edge, Modifiers, Point, RowHeights, edge_at,
    hit_test_rows,
};
use crate::automation_lane::{
    LaneHit, LanePoint, LaneView, ShapeMenu, add_point, automation_points, bend_from_drag,
    can_curve, hit, set_shape_command, shape_menu, shift_segment, tempo_map_of,
};
use crate::document::DocumentModel;
use crate::editor::{AUTOMATION_LANE_HEIGHT, Snap, Tool, automation_lane_height, controllers_key};
use crate::mixer::MixerModel;
use crate::strip_chart::{StripLane, StripPoint, erase_command, free_points, line_command, v32};
use crate::view::StripFocus;

pub use tempo::{TempoDrag, TempoDragKind, tempo_range};

/// The gap between a lane row's edges and its line's top and bottom, so a
/// point at either end can still be grabbed.
pub const LANE_INSET: f32 = 4.;

/// One row of the arrange window: a track, or one of its open lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayRow {
    Track {
        lane: u64,
    },
    /// Lane `slot` of track `lane`, showing `target`.
    Automation {
        lane: u64,
        slot: usize,
        target: AutomationTargetRow,
    },
}

impl DisplayRow {
    /// The track the row belongs to.
    pub fn lane(&self) -> u64 {
        match *self {
            DisplayRow::Track { lane } | DisplayRow::Automation { lane, .. } => lane,
        }
    }

    pub fn is_track(&self) -> bool {
        matches!(self, DisplayRow::Track { .. })
    }
}

/// The display rows of `tracks` (in order) of sequence `seq`: each track
/// followed by its open lanes in `open` (keyed by `controllers_key`), in
/// order.
pub fn display_rows(
    tracks: &[u64],
    open: &BTreeMap<String, Vec<AutomationTargetRow>>,
    seq: u64,
) -> Vec<DisplayRow> {
    let mut rows = Vec::with_capacity(tracks.len());
    for &lane in tracks {
        rows.push(DisplayRow::Track { lane });
        if let Some(targets) = open.get(&controllers_key(seq, lane)) {
            rows.extend(
                targets
                    .iter()
                    .enumerate()
                    .map(|(slot, &target)| DisplayRow::Automation { lane, slot, target }),
            );
        }
    }
    rows
}

/// Whose automation mode an arrange lane follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeOwner {
    /// The strip with this ID.
    Strip(u64),
    /// The VCA with this ID.
    Vca(u64),
}

/// A group of a lane's value picker.
#[derive(Debug, Clone, PartialEq)]
pub struct PickerGroup {
    pub title: String,
    pub entries: Vec<PickerEntry>,
}

/// One choice of a lane's value picker.
#[derive(Debug, Clone, PartialEq)]
pub struct PickerEntry {
    pub target: AutomationTargetRow,
    pub label: String,
    /// The track already has automation for it (the dot).
    pub automated: bool,
    /// "also on ‹track›": another track of the sequence automates it too.
    pub also_on: Option<String>,
}

/// A press on a lane: what it touched, where (in canvas points), the tool
/// and the modifiers held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LanePress {
    pub hit: LaneHit,
    pub from: (f32, f32),
    pub tool: Tool,
    pub modifiers: Modifiers,
}

/// What a lane drag does; fixed when it begins.
#[derive(Debug, Clone, PartialEq)]
pub enum LaneDragKind {
    /// The Arrow on a point: the selected points `ids` move by `dt` ticks
    /// (the pressed point at `anchor` lands on the snap) and by `dv`.
    /// `earliest` is the first of their ticks: none moves before tick 0.
    Move {
        anchor: i64,
        earliest: i64,
        ids: Vec<u64>,
        dt: i64,
        dv: f64,
    },
    /// A plain Arrow drag on segment `seg`: both its ends move by `dv`.
    Shift { seg: usize, dv: f64 },
    /// An Option drag on segment `seg` (its first point is event `id`):
    /// its shape at the press and now.
    Bend {
        seg: usize,
        id: u64,
        start: SegmentShapeRow,
        shape: SegmentShapeRow,
    },
    /// The Arrow on empty space: a rubber band; Shift adds to the
    /// selection.
    Band { add: bool },
    /// The Pencil: a free line through these ticks and values.
    Draw { points: Vec<(i64, f64)> },
    /// The Eraser: the swept ticks go.
    Erase,
    /// A drag that writes nothing (a bend on a lane that cannot curve).
    Nothing,
}

/// A lane drag in progress: the press and the pointer in canvas points,
/// and the press as a tick and a value.
#[derive(Debug, Clone, PartialEq)]
pub struct LaneDrag {
    pub seq: u64,
    pub lane: u64,
    pub slot: usize,
    pub target: AutomationTargetRow,
    /// The press as given, in the canvas points of the press: it names
    /// the drag, and is not read through a later view.
    pub from: (f32, f32),
    pub to: (f32, f32),
    /// The tick and value pressed, read through the view at the press. An
    /// auto-scroll during the drag does not move them.
    pub press: (i64, f64),
    /// The press in the latest view's canvas points (where a rubber
    /// band's corner is drawn).
    pub shown_from: (f32, f32),
    pub kind: LaneDragKind,
}

/// The lanes' view state on the document: the drags in progress (an
/// automation lane's, the tempo lane's). The selected points are in the
/// document's selection, with every other event. Not saved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArrangeLanes {
    drag: Option<LaneDrag>,
    tempo: Option<TempoDrag>,
    /// The lane last worked in, until something else is selected: Paste
    /// puts automation points into its value.
    used: Option<UsedLane>,
}

/// An arrange lane: track `lane` of `seq`, showing `target`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UsedLane {
    pub(crate) seq: u64,
    pub(crate) lane: u64,
    pub(crate) target: AutomationTargetRow,
}

impl ArrangeLanes {
    /// Something else is selected: no lane is in use.
    pub(crate) fn leave(&mut self) {
        self.used = None;
    }
}

/// The mixer's strips, VCAs and destinations, as the lanes read them.
struct LaneMixer {
    strips: Vec<StripRow>,
    vcas: Vec<VcaRow>,
    dests: Vec<DestRow>,
}

impl LaneMixer {
    fn strip(&self, id: u64) -> Option<&StripRow> {
        self.strips.iter().find(|s| s.id == id)
    }

    fn master(&self) -> Option<u64> {
        self.strips
            .iter()
            .find(|s| matches!(s.kind, StripKindRow::Master))
            .map(|s| s.id)
    }
}

/// Whether `t` may have an arrange lane: the master has no pan.
fn allowed(t: &AutomationTargetRow, master: Option<u64>) -> bool {
    !matches!(*t, AutomationTargetRow::StripPan { strip } if Some(strip) == master)
}

/// Whether `events` hold automation for `t`.
fn automates(events: &[EventRow], t: AutomationTargetRow) -> bool {
    events
        .iter()
        .any(|e| e.kind == EventKindRow::Automation && e.automation.map(|a| a.target) == Some(t))
}

/// A new automation point of `t`.
fn automation_row(
    t: AutomationTargetRow,
    tick: i64,
    value: f64,
    shape: SegmentShapeRow,
) -> EventRow {
    EventRow {
        automation: Some(AutomationRow {
            target: t,
            value,
            shape,
        }),
        value: v32(value),
        duration: 0,
        ..EventRow::blank(0, tick, EventKindRow::Automation)
    }
}

/// Event `e` moved to `tick` and `value`. Everything else, its shape
/// included, comes along.
fn replace(e: &EventRow, tick: i64, value: f64) -> EditCommand {
    let mut row = e.clone();
    row.tick = tick;
    if let Some(a) = row.automation.as_mut() {
        a.value = value;
    }
    row.value = v32(value);
    EditCommand::Event {
        edit: EventEdit::Replace { event: e.id, row },
    }
}

/// `d` with its pointer at `d.to` in `view`; a Move snaps with `snap`
/// over `meter`.
fn follow(
    d: &mut LaneDrag,
    view: &LaneView,
    snap: &Snap,
    meter: &[vizdaw_ffi::events::MeterEntryRow],
) {
    let (from, to) = (d.from, d.to);
    let dv = view.value_at(to.1) - view.value_at(from.1);
    d.shown_from = (view.axis.x(d.press.0), view.y(d.press.1));
    let press = d.press;
    match &mut d.kind {
        LaneDragKind::Move {
            anchor,
            earliest,
            dt,
            dv: v,
            ..
        } => {
            let raw = view
                .axis
                .tick_at(to.0)
                .saturating_sub(view.axis.tick_at(from.0));
            let snapped = snap
                .apply(anchor.saturating_add(raw), meter)
                .saturating_sub(*anchor);
            *dt = snapped.max(-(*earliest).max(0));
            *v = dv;
        }
        LaneDragKind::Shift { dv: v, .. } => *v = dv,
        LaneDragKind::Bend { start, shape, .. } => {
            *shape = bend_from_drag(*start, to.1 - from.1, view.height);
        }
        LaneDragKind::Draw { points } => {
            if points.is_empty() {
                points.push(press);
            }
            points.push((view.axis.tick_at(to.0), view.value_at(to.1)));
        }
        LaneDragKind::Band { .. } | LaneDragKind::Erase | LaneDragKind::Nothing => {}
    }
}

// MARK: Rows and lanes

impl DocumentModel {
    /// The shown sequence's display rows: each track that is not hidden,
    /// then its open lanes. With no lane open anywhere, one row per track
    /// (no reads).
    pub fn arrange_rows(&self) -> Vec<DisplayRow> {
        let tracks: Vec<u64> = self.visible_lanes().map(|l| l.id).collect();
        let open = match self.selected_seq() {
            Some(seq) if !self.layout().automation_lanes.is_empty() => tracks
                .iter()
                .map(|&lane| (controllers_key(seq, lane), self.arrange_lanes(seq, lane)))
                .filter(|(_, list)| !list.is_empty())
                .collect(),
            _ => BTreeMap::new(),
        };
        display_rows(&tracks, &open, self.selected_seq().unwrap_or(0))
    }

    /// The targets of track `lane`'s open lanes, in order: the saved ones
    /// without those whose strip, plug-in slot, destination or VCA is gone
    /// (a track that was deleted is never shown).
    pub fn arrange_lanes(&self, seq: u64, lane: u64) -> Vec<AutomationTargetRow> {
        let Some(saved) = self
            .layout()
            .automation_lanes
            .get(&controllers_key(seq, lane))
            .filter(|s| !s.is_empty())
        else {
            return vec![];
        };
        let targets = self.automation_targets();
        saved
            .iter()
            .copied()
            .filter(|t| targets.names.knows(t))
            .collect()
    }

    /// The height of lane `slot` of track `lane` (the usual one when there
    /// is no such lane).
    pub fn arrange_lane_height(&self, seq: u64, lane: u64, slot: usize) -> f32 {
        self.arrange_lanes(seq, lane)
            .get(slot)
            .map_or(AUTOMATION_LANE_HEIGHT, |t| {
                self.saved_lane_height(seq, lane, *t)
            })
    }

    fn saved_lane_height(&self, seq: u64, lane: u64, target: AutomationTargetRow) -> f32 {
        self.layout()
            .automation_lane_heights
            .get(&controllers_key(seq, lane))
            .and_then(|list| list.iter().find(|(t, _)| *t == target))
            .map_or(AUTOMATION_LANE_HEIGHT, |(_, h)| *h)
    }

    /// Lane `slot` of track `lane` is `height` points high, held to
    /// `AUTOMATION_LANE_HEIGHTS`. View state: no edit, no undo step.
    /// Nothing changes for a lane that is not there or no number.
    pub fn set_arrange_lane_height(&mut self, seq: u64, lane: u64, slot: usize, height: f32) {
        let Some(&target) = self.arrange_lanes(seq, lane).get(slot) else {
            return;
        };
        let Some(height) = automation_lane_height(height) else {
            return;
        };
        if self.saved_lane_height(seq, lane, target) == height {
            return;
        }
        let key = controllers_key(seq, lane);
        self.update_layout(|l| {
            let list = l.automation_lane_heights.entry(key.clone()).or_default();
            list.retain(|(t, _)| *t != target);
            if height != AUTOMATION_LANE_HEIGHT {
                list.push((target, height));
            }
            if list.is_empty() {
                l.automation_lane_heights.remove(&key);
            }
        });
    }

    /// The height of track `lane`'s own row.
    pub fn track_row_height(&self, seq: u64, lane: u64) -> f32 {
        self.layout()
            .track_heights
            .get(&controllers_key(seq, lane))
            .copied()
            .unwrap_or(AUTOMATION_LANE_HEIGHT)
    }

    /// Track `lane`'s own row is `height` points tall, held to
    /// `AUTOMATION_LANE_HEIGHTS`. View state: no edit, no undo step.
    /// Nothing changes for a track that is not there or no number.
    pub fn set_track_row_height(&mut self, seq: u64, lane: u64, height: f32) {
        let Some(height) = automation_lane_height(height) else {
            return;
        };
        if self.track_row_height(seq, lane) == height
            || !self.lane_rows(seq).iter().any(|l| l.id == lane)
        {
            return;
        }
        let key = controllers_key(seq, lane);
        self.update_layout(|l| {
            if height == AUTOMATION_LANE_HEIGHT {
                l.track_heights.remove(&key);
            } else {
                l.track_heights.insert(key, height);
            }
        });
    }

    /// The display rows ([`Self::arrange_rows`]) that are not of the usual
    /// height.
    pub fn arrange_row_heights(&self) -> RowHeights {
        let Some(seq) = self.selected_seq() else {
            return RowHeights::default();
        };
        let l = self.layout();
        if l.automation_lane_heights.is_empty() && l.track_heights.is_empty() {
            return RowHeights::default();
        }
        RowHeights::new(self.arrange_rows().iter().enumerate().filter_map(|(i, r)| {
            let h = match *r {
                DisplayRow::Track { lane } => self.track_row_height(seq, lane),
                DisplayRow::Automation { lane, target, .. } => {
                    self.saved_lane_height(seq, lane, target)
                }
            };
            (h != AUTOMATION_LANE_HEIGHT).then_some((i, h))
        }))
    }

    /// Opens or closes track `lane`'s lanes. Closing clears the list (the
    /// events stay). Opening shows one lane: the first target the track
    /// already automates, else the fader of the strip it plays through,
    /// else Velocity Scale for a track with no strip, else the master's
    /// fader for one that plays nothing.
    pub fn toggle_arrange_lanes(&mut self, seq: u64, lane: u64) {
        let open = self.arrange_lanes(seq, lane);
        if !open.is_empty() {
            self.forget_lane_view(seq, lane, &open);
            self.write_arrange_lanes(seq, lane, vec![]);
            return;
        }
        if let Some(t) = self.first_lane_target(seq, lane) {
            self.write_arrange_lanes(seq, lane, vec![t]);
        }
    }

    /// Adds a lane for the first target of the picker not yet shown.
    pub fn add_arrange_lane(&mut self, seq: u64, lane: u64) {
        let mut list = self.arrange_lanes(seq, lane);
        let next = self
            .lane_picker(seq, lane)
            .into_iter()
            .flat_map(|g| g.entries)
            .map(|e| e.target)
            .find(|t| !list.contains(t));
        if let Some(t) = next {
            list.push(t);
            self.write_arrange_lanes(seq, lane, list);
        }
    }

    /// Hides lane `slot` of track `lane`; its events stay.
    pub fn close_arrange_lane(&mut self, seq: u64, lane: u64, slot: usize) {
        let mut list = self.arrange_lanes(seq, lane);
        if slot >= list.len() {
            return;
        }
        let gone = list.remove(slot);
        self.forget_lane_view(seq, lane, &[gone]);
        self.write_arrange_lanes(seq, lane, list);
    }

    /// Whether track `lane` of `seq` has an open lane showing `target`.
    pub fn arrange_lane_shows(&self, seq: u64, lane: u64, target: AutomationTargetRow) -> bool {
        self.arrange_lanes(seq, lane).contains(&target)
    }

    /// Shows a lane for exactly `target` on track `lane` (`ui.automation_lane`):
    /// added after the open ones, or the only one. Nothing changes when
    /// it shows already. Refused, with the reason, for a track not in `seq`,
    /// the master's pan, and a target the mixer does not have.
    pub fn show_arrange_lane(
        &mut self,
        seq: u64,
        lane: u64,
        target: AutomationTargetRow,
    ) -> Result<(), String> {
        if !self.lane_rows(seq).iter().any(|l| l.id == lane) {
            return Err(format!("Track {lane} is not in sequence {seq}."));
        }
        if !allowed(&target, self.lane_mixer().master())
            || !self.automation_targets().names.knows(&target)
        {
            return Err("That target has no lane: the master has no pan, and the song must have what a lane shows.".into());
        }
        let mut list = self.arrange_lanes(seq, lane);
        if !list.contains(&target) {
            list.push(target);
            self.write_arrange_lanes(seq, lane, list);
        }
        Ok(())
    }

    /// Hides the lane of track `lane` that shows `target`; its events stay.
    /// Nothing changes when none shows it.
    pub fn hide_arrange_lane(&mut self, seq: u64, lane: u64, target: AutomationTargetRow) {
        if let Some(slot) = self
            .arrange_lanes(seq, lane)
            .iter()
            .position(|t| *t == target)
        {
            self.close_arrange_lane(seq, lane, slot);
        }
    }

    /// Lane `slot` of track `lane` shows `target` instead. Nothing changes
    /// for the master's pan, or a target another lane of the track already
    /// shows.
    pub fn set_arrange_lane_target(
        &mut self,
        seq: u64,
        lane: u64,
        slot: usize,
        target: AutomationTargetRow,
    ) {
        let mut list = self.arrange_lanes(seq, lane);
        if slot >= list.len() || list.contains(&target) {
            return;
        }
        if !allowed(&target, self.lane_mixer().master()) {
            return;
        }
        let height = self.saved_lane_height(seq, lane, list[slot]);
        let used = self.used_lane();
        let gone = std::mem::replace(&mut list[slot], target);
        self.unselect_points(seq, lane, &[gone]);
        if self
            .arrange_lanes
            .drag
            .as_ref()
            .is_some_and(|d| (d.seq, d.lane, d.slot) == (seq, lane, slot))
        {
            self.arrange_lanes.drag = None;
        }
        self.write_arrange_lanes(seq, lane, list);
        self.set_arrange_lane_height(seq, lane, slot, height);
        // The lane in use stays so with its new value.
        if used.is_some_and(|u| (u.seq, u.lane, u.target) == (seq, lane, gone)) {
            self.use_lane(seq, lane, target);
        }
    }

    /// Track `lane`'s lane picker: the controls of the strip it plays
    /// through (fader, pan, mute, solo, each send), then one group per
    /// plug-in of that strip with its automatable, visible parameters.
    /// Automated targets come first in each group. A track with no strip
    /// lists Velocity Scale instead. The master's controls and plug-ins and
    /// the VCAs' faders follow on every track.
    pub fn lane_picker(&self, seq: u64, lane: u64) -> Vec<PickerGroup> {
        let rows = self.lane_rows(seq);
        let Some(row) = rows.iter().find(|l| l.id == lane) else {
            return vec![];
        };
        let tracks: Vec<(u64, String, std::sync::Arc<[EventRow]>)> = rows
            .iter()
            .map(|l| (l.id, l.name.clone(), self.lane_events(seq, l.id)))
            .collect();
        let entry = |target: AutomationTargetRow, label: String| PickerEntry {
            target,
            label,
            automated: tracks
                .iter()
                .any(|(id, _, ev)| *id == lane && automates(ev, target)),
            also_on: tracks
                .iter()
                .find(|(id, _, ev)| *id != lane && automates(ev, target))
                .map(|(_, name, _)| format!("also on {name}")),
        };
        let group = |title: String, mut entries: Vec<PickerEntry>| {
            entries.sort_by_key(|e| !e.automated);
            PickerGroup { title, entries }
        };
        let mix = self.lane_mixer();
        let targets = self.automation_targets();
        use AutomationTargetRow as T;
        // Strip `st`'s controls, then its plug-ins (named with `of`).
        let strip_groups = |st: &StripRow, of: &str| {
            let mut out = vec![];
            let s = st.id;
            let mut controls = vec![entry(T::StripFader { strip: s }, "Fader".into())];
            if !matches!(st.kind, StripKindRow::Master) {
                controls.push(entry(T::StripPan { strip: s }, "Pan".into()));
            }
            controls.push(entry(T::StripMute { strip: s }, "Mute".into()));
            controls.push(entry(T::StripSolo { strip: s }, "Solo".into()));
            for (i, send) in st.sends.iter().enumerate() {
                let bus = mix
                    .strip(send.target)
                    .map_or_else(|| format!("Bus {}", send.target), |b| b.name.clone());
                let t = T::SendLevel {
                    strip: s,
                    send: crate::mixer::send_index(i),
                };
                controls.push(entry(t, format!("Send {} to {bus}", i + 1)));
            }
            out.push(group(st.name.clone(), controls));
            for slot in MixerModel::slots(st) {
                let params = targets
                    .names
                    .params
                    .get(&slot.id)
                    .map_or(&[][..], |p| &p[..]);
                if params.is_empty() {
                    continue;
                }
                let entries = params
                    .iter()
                    .map(|p| {
                        let t = T::PluginParam {
                            slot: slot.id,
                            param: p.id,
                        };
                        entry(t, p.name.clone())
                    })
                    .collect();
                out.push(group(format!("{}{of}", slot.plugin.name), entries));
            }
            out
        };
        let master = mix.master().and_then(|id| mix.strip(id));
        let own = StripFocus::strip_of(row, &mix.dests, &mix.strips);
        let mut out = match own.and_then(|id| mix.strip(id)) {
            Some(st) => strip_groups(st, ""),
            None => row
                .midi_dest
                .map(|dest| {
                    let t = T::VelocityScale { dest };
                    vec![group(
                        "Velocity Scale".into(),
                        vec![entry(t, "Velocity Scale".into())],
                    )]
                })
                .unwrap_or_default(),
        };
        if let Some(st) = master {
            out.extend(strip_groups(st, &format!(" \u{b7} {}", st.name)));
        }
        if !mix.vcas.is_empty() {
            let faders = mix
                .vcas
                .iter()
                .map(|v| {
                    let t = T::VcaFader { vca: v.id };
                    entry(t, targets.names.title(&t))
                })
                .collect();
            out.push(group("VCAs".into(), faders));
        }
        out
    }

    /// The flat line of an empty lane (Ruling L2): `target`'s value in
    /// the mixer now, normalised as automation stores it. Velocity Scale
    /// rests at 100 %. `None` when the mixer does not have it.
    pub fn arrange_lane_level(&self, target: AutomationTargetRow) -> Option<f64> {
        use AutomationTargetRow as T;
        let mix = self.lane_mixer();
        let switch = |on: bool| if on { 1. } else { 0. };
        Some(match target {
            T::StripFader { strip } => fader_norm(mix.strip(strip)?.gain_db),
            T::StripPan { strip } => pan_norm(mix.strip(strip)?.pan),
            T::StripMute { strip } => switch(mix.strip(strip)?.mute),
            T::StripSolo { strip } => switch(mix.strip(strip)?.solo),
            T::SendLevel { strip, send } => {
                fader_norm(mix.strip(strip)?.sends.get(usize::from(send))?.level_db)
            }
            T::PluginParam { slot, param } => {
                let targets = self.automation_targets();
                let p = targets.names.param(slot, param)?;
                let span = p.max - p.min;
                if span > 0. && span.is_finite() && p.value.is_finite() {
                    ((p.value - p.min) / span).clamp(0., 1.)
                } else {
                    0.
                }
            }
            T::VelocityScale { .. } => 0.5,
            T::VcaFader { vca } => fader_norm(mix.vcas.iter().find(|v| v.id == vca)?.gain_db),
        })
    }

    /// The automation mode that decides whether a lane of `target` plays
    /// and writes, and whose it is.
    /// `None` for Velocity Scale (it has none) and for what the mixer does
    /// not have or has not read yet.
    pub fn lane_mode(&self, target: AutomationTargetRow) -> Option<(ModeOwner, AutomationModeRow)> {
        use AutomationTargetRow as T;
        let mix = self.mixer()?.snapshot();
        let strip = match target {
            T::StripFader { strip }
            | T::StripPan { strip }
            | T::StripMute { strip }
            | T::StripSolo { strip }
            | T::SendLevel { strip, .. } => mix.strips.iter().find(|s| s.id == strip)?,
            T::PluginParam { slot, .. } => mix
                .strips
                .iter()
                .find(|s| MixerModel::slots(s).any(|x| x.id == slot))?,
            T::VcaFader { vca } => {
                let v = mix.vcas.iter().find(|v| v.id == vca)?;
                return Some((ModeOwner::Vca(v.id), v.automation));
            }
            T::VelocityScale { .. } => return None,
        };
        Some((ModeOwner::Strip(strip.id), strip.automation))
    }

    /// The first lane a track opens (see [`Self::toggle_arrange_lanes`]).
    fn first_lane_target(&self, seq: u64, lane: u64) -> Option<AutomationTargetRow> {
        let mix = self.lane_mixer();
        let master = mix.master();
        let targets = self.automation_targets();
        let events = self.lane_events(seq, lane);
        let automated = events
            .iter()
            .filter(|e| e.kind == EventKindRow::Automation)
            .filter_map(|e| e.automation.map(|a| a.target))
            .find(|t| allowed(t, master) && targets.names.knows(t));
        if automated.is_some() {
            return automated;
        }
        let rows = self.lane_rows(seq);
        let row = rows.iter().find(|l| l.id == lane)?;
        let fader = |strip| AutomationTargetRow::StripFader { strip };
        StripFocus::strip_of(row, &mix.dests, &mix.strips)
            .map(fader)
            .or_else(|| {
                row.midi_dest
                    .map(|dest| AutomationTargetRow::VelocityScale { dest })
            })
            .or_else(|| master.map(fader))
    }

    /// The mixer model's strips, VCAs and destinations; read from the session
    /// when the mixer was not made yet.
    fn lane_mixer(&self) -> LaneMixer {
        match self.mixer() {
            Some(m) => LaneMixer {
                strips: m.snapshot().strips.clone(),
                vcas: m.snapshot().vcas.clone(),
                dests: m.destinations().to_vec(),
            },
            None => {
                let (strips, vcas) = self
                    .session
                    .mixer()
                    .map(|m| (m.strips, m.vcas))
                    .unwrap_or_default();
                LaneMixer {
                    strips,
                    vcas,
                    dests: self.session.destinations().unwrap_or_default(),
                }
            }
        }
    }

    /// Writes track `lane`'s lanes into the layout (none: the key goes),
    /// and forgets the heights of the lanes that closed.
    fn write_arrange_lanes(&mut self, seq: u64, lane: u64, list: Vec<AutomationTargetRow>) {
        let key = controllers_key(seq, lane);
        self.update_layout(|l| {
            if let Some(heights) = l.automation_lane_heights.get_mut(&key) {
                heights.retain(|(t, _)| list.contains(t));
                if heights.is_empty() {
                    l.automation_lane_heights.remove(&key);
                }
            }
            if list.is_empty() {
                l.automation_lanes.remove(&key);
            } else {
                l.automation_lanes.insert(key, list);
            }
        });
    }

    /// The lanes of track `lane` showing `gone` closed: none of their
    /// points stays selected out of sight, and a drag on the track is
    /// dropped.
    fn forget_lane_view(&mut self, seq: u64, lane: u64, gone: &[AutomationTargetRow]) {
        self.unselect_points(seq, lane, gone);
        if self
            .arrange_lanes
            .drag
            .as_ref()
            .is_some_and(|d| (d.seq, d.lane) == (seq, lane))
        {
            self.arrange_lanes.drag = None;
        }
    }
}

// MARK: Hit testing

impl DocumentModel {
    /// Where display row `row`'s lane line sits in `frame`.
    pub fn arrange_lane_view(&self, frame: &ArrangementFrame, row: usize) -> LaneView {
        let g = &frame.geometry;
        LaneView {
            axis: frame.axis,
            top: g.row_top(row) + LANE_INSET,
            height: (g.row_height(row) - 2. * LANE_INSET).max(1.),
            min: 0.,
            max: 1.,
        }
    }

    /// What body point `at` lands on: in the top band, the tempo lane;
    /// below it, through the display rows, a track row's blocks or a
    /// lane's points and segments.
    pub fn arrange_hit(&self, frame: &ArrangementFrame, at: Point) -> ArrangementHit {
        let band = frame.geometry.top_band;
        if band > 0.
            && (0. ..band).contains(&at.y)
            && let Some(seq) = self.selected_seq()
        {
            return ArrangementHit::Tempo {
                hit: self.tempo_hit(frame, seq, (at.x, at.y)),
            };
        }
        let rows = self.arrange_rows();
        let seq = self.selected_seq().unwrap_or(0);
        let found = hit_test_rows(
            &frame.geometry,
            &frame.axis,
            &rows,
            |lane| self.blocks(lane),
            |row, lane, _, target| {
                let points = self.shown_points(seq, lane, target);
                let view = self.arrange_lane_view(frame, row);
                hit(&points, &view, &self.lane_tempo(seq), (at.x, at.y))
            },
            at,
        );
        // A region's edge zone (slice midi-regions Task 10), after the
        // handles the canvas looks for first.
        if let ArrangementHit::Block { lane, index } = found
            && let Some(edge) = self.block_edge(frame, lane, index, at)
        {
            return ArrangementHit::Edge { lane, index, edge };
        }
        found
    }

    /// The edge zone of block `index` of track `lane` under `at`.
    fn block_edge(
        &self,
        frame: &ArrangementFrame,
        lane: u64,
        index: usize,
        at: Point,
    ) -> Option<Edge> {
        let g = &frame.geometry;
        let row = g.row_at(at.y, self.arrange_rows().len())?;
        let blocks = self.blocks(lane);
        edge_at(
            blocks.get(index)?,
            &frame.axis,
            g.row_top(row),
            g.row_height(row),
            at,
        )
    }

    /// The pointer's shape at body point `at` with `tool` (slice
    /// midi-regions Task 10): a trim over a region's edge zone with the
    /// Arrow; with the Split tool over a MIDI or audio region (its edge
    /// zones too), the cut at the pointer's tick, on `snap` (Task 11).
    pub fn arrange_cursor(
        &self,
        frame: &ArrangementFrame,
        at: Point,
        tool: Tool,
        snap: &Snap,
    ) -> ArrangeCursor {
        let hit = self.arrange_hit(frame, at);
        match (tool, &hit) {
            (Tool::Arrow, ArrangementHit::Edge { edge, .. }) => ArrangeCursor::Trim(*edge),
            (Tool::Split, _) => match hit.block() {
                Some((lane, index))
                    if self.blocks(lane).get(index).is_some_and(|b| {
                        matches!(b.kind, BlockKind::MidiRegion | BlockKind::AudioRegion)
                    }) =>
                {
                    ArrangeCursor::SplitAt(self.split_tick(frame.axis.tick_at(at.x), snap))
                }
                _ => ArrangeCursor::Default,
            },
            _ => ArrangeCursor::Default,
        }
    }

    /// Where the Split tool cuts at `tick`: on `snap` in the shown
    /// sequence's meter.
    pub(crate) fn split_tick(&self, tick: i64, snap: &Snap) -> i64 {
        let meter = self
            .selected_seq()
            .map(|seq| self.lane_meter(seq))
            .unwrap_or_default();
        snap.apply(tick, &meter)
    }

    /// Sequence `seq`'s tempo map (the default one when it is unknown).
    pub(crate) fn lane_tempo(&self, seq: u64) -> core_model::tempo::TempoMap {
        self.sequence_info(seq)
            .map(|i| tempo_map_of(&i.tempo))
            .unwrap_or_default()
    }
}

// MARK: Edits

impl DocumentModel {
    /// The selected points of the shown sequence's open lanes (event IDs).
    pub fn lane_selection(&self) -> BTreeSet<u64> {
        self.picked_lanes().into_iter().flat_map(|p| p.2).collect()
    }

    /// The open lanes with selected points: the track, the target and
    /// those points.
    fn picked_lanes(&self) -> Vec<(u64, AutomationTargetRow, Vec<u64>)> {
        let Some(seq) = self.selected_seq() else {
            return vec![];
        };
        if self.selection().events.is_empty() {
            return vec![];
        }
        self.arrange_rows()
            .iter()
            .filter_map(|row| match *row {
                DisplayRow::Automation { lane, target, .. } => {
                    let picked: Vec<u64> = self
                        .stored_points(seq, lane, target)
                        .iter()
                        .filter_map(|p| p.id)
                        .filter(|id| self.is_event_selected(*id))
                        .collect();
                    (!picked.is_empty()).then_some((lane, target, picked))
                }
                DisplayRow::Track { .. } => None,
            })
            .collect()
    }

    /// Selects points `ids` of track `lane`, and the track; `adding` keeps
    /// what is selected already.
    fn pick_points(&mut self, seq: u64, lane: u64, ids: &[u64], adding: bool) {
        let r = LaneRef { seq, lane };
        let mut s = if adding {
            self.selection().clone()
        } else {
            SelectionRow {
                time_range: None,
                lanes: vec![],
                events: vec![],
            }
        };
        for id in ids {
            if !s.events.contains(id) {
                s.events.push(*id);
            }
        }
        if !s.lanes.contains(&r) {
            s.lanes.push(r);
        }
        if s != *self.selection() {
            self.set_selection(s);
        }
    }

    /// Takes events `ids` out of the selection.
    fn unpick(&mut self, ids: &[u64]) {
        let mut s = self.selection().clone();
        s.events.retain(|id| !ids.contains(id));
        if s != *self.selection() {
            self.set_selection(s);
        }
    }

    /// Takes the points of `targets` on track `lane` out of the selection.
    fn unselect_points(&mut self, seq: u64, lane: u64, targets: &[AutomationTargetRow]) {
        if self.selection().events.is_empty() {
            return;
        }
        let ids: Vec<u64> = targets
            .iter()
            .flat_map(|&t| self.stored_points(seq, lane, t))
            .filter_map(|p| p.id)
            .filter(|id| self.is_event_selected(*id))
            .collect();
        self.unpick(&ids);
    }

    /// Select All while only lane points are selected: every point of the
    /// lanes they are in. Whether that was so.
    pub(crate) fn lane_select_all(&mut self) -> bool {
        let Some(seq) = self.selected_seq() else {
            return false;
        };
        let picked = self.picked_lanes();
        let points: BTreeSet<u64> = picked.iter().flat_map(|p| p.2.clone()).collect();
        if points.is_empty() || !self.selection().events.iter().all(|e| points.contains(e)) {
            return false;
        }
        let mut s = SelectionRow {
            time_range: None,
            lanes: vec![],
            events: vec![],
        };
        for (lane, target, _) in picked {
            let r = LaneRef { seq, lane };
            if !s.lanes.contains(&r) {
                s.lanes.push(r);
            }
            let ids = self.stored_points(seq, lane, target);
            s.events.extend(ids.iter().filter_map(|p| p.id));
        }
        self.set_selection(s);
        true
    }

    /// The lane showing `target` on track `lane` is the one in use.
    pub(crate) fn use_lane(&mut self, seq: u64, lane: u64, target: AutomationTargetRow) {
        self.arrange_lanes.used = Some(UsedLane { seq, lane, target });
    }

    /// The lane in use, while it is open in the shown sequence.
    pub(crate) fn used_lane(&self) -> Option<UsedLane> {
        self.arrange_lanes.used.filter(|u| {
            self.selected_seq() == Some(u.seq)
                && self.visible_lanes().any(|l| l.id == u.lane)
                && self.arrange_lane_shows(u.seq, u.lane, u.target)
        })
    }

    /// `row`, an automation point, as a point of `t`: at the same height
    /// in its lane; on or off for a switch, and straight where nothing
    /// curves.
    pub(crate) fn point_for(&self, row: &EventRow, t: AutomationTargetRow) -> EventRow {
        let Some(a) = row.automation else {
            return row.clone();
        };
        let switch = matches!(
            t,
            AutomationTargetRow::StripMute { .. } | AutomationTargetRow::StripSolo { .. }
        );
        let value = if switch {
            f64::from(u8::from(a.value >= 0.5))
        } else {
            a.value
        };
        let shape = if self.lane_can_curve(t) {
            a.shape
        } else {
            SegmentShapeRow::Straight
        };
        EventRow {
            automation: Some(AutomationRow {
                target: t,
                value,
                shape,
            }),
            value: v32(value),
            ..row.clone()
        }
    }

    /// The lane drag in progress.
    pub fn lane_drag_state(&self) -> Option<&LaneDrag> {
        self.arrange_lanes.drag.as_ref()
    }

    /// Lane `slot` of track `lane`'s points as drawn: a move, a segment
    /// shift or a bend in progress shows; nothing is sent until release.
    pub fn lane_points(&self, seq: u64, lane: u64, slot: usize) -> Vec<LanePoint> {
        let Some(t) = self.lane_target(seq, lane, slot) else {
            return vec![];
        };
        let mut points = self.shown_points(seq, lane, t);
        let Some(d) = self
            .arrange_lanes
            .drag
            .as_ref()
            .filter(|d| (d.seq, d.lane, d.slot) == (seq, lane, slot))
        else {
            return points;
        };
        match &d.kind {
            LaneDragKind::Move { ids, dt, dv, .. } => {
                for p in points
                    .iter_mut()
                    .filter(|p| p.id.is_some_and(|id| ids.contains(&id)))
                {
                    p.tick = p.tick.saturating_add(*dt).max(0);
                    p.value = (p.value + dv).clamp(0., 1.);
                }
                points.sort_by_key(|p| p.tick);
            }
            LaneDragKind::Shift { seg, dv } => {
                for (i, v) in shift_segment(&points, *seg, *dv, 0., 1.) {
                    if let Some(p) = points.get_mut(i) {
                        p.value = v;
                    }
                }
            }
            LaneDragKind::Bend { seg, shape, .. } => {
                if let Some(p) = points.get_mut(*seg) {
                    p.shape = *shape;
                }
            }
            _ => {}
        }
        points
    }

    /// A click (no drag) on lane `slot` of track `lane`: the Arrow selects
    /// a point (Shift adds or removes it) and, elsewhere, only the track;
    /// the Pencil adds a point on empty space, copying the
    /// shape of the segment it lands in; the Eraser deletes a point.
    /// Whether the document changed.
    pub fn lane_click(
        &mut self,
        seq: u64,
        lane: u64,
        slot: usize,
        hit: LaneHit,
        tool: Tool,
        modifiers: Modifiers,
    ) -> bool {
        let target = self.lane_target(seq, lane, slot);
        let changed = self.lane_clicked(seq, lane, slot, hit, tool, modifiers);
        if let Some(t) = target {
            self.use_lane(seq, lane, t);
        }
        changed
    }

    fn lane_clicked(
        &mut self,
        seq: u64,
        lane: u64,
        slot: usize,
        hit: LaneHit,
        tool: Tool,
        modifiers: Modifiers,
    ) -> bool {
        let Some(t) = self.lane_target(seq, lane, slot) else {
            return false;
        };
        let points = self.stored_points(seq, lane, t);
        let id_at = |i: usize| points.get(i).and_then(|p| p.id);
        match (tool.in_editor(), hit) {
            (Tool::Arrow, LaneHit::Point(i)) => {
                let Some(id) = id_at(i) else {
                    return false;
                };
                if modifiers.shift && self.is_event_selected(id) {
                    self.unpick(&[id]);
                } else {
                    self.pick_points(seq, lane, &[id], modifiers.shift);
                }
                false
            }
            (Tool::Arrow, _) => {
                if !modifiers.shift {
                    self.pick_points(seq, lane, &[], false);
                }
                false
            }
            (Tool::Pencil, LaneHit::Empty { tick, value }) => {
                let tick = self.lane_snap(seq, tick).max(0);
                let value = value.clamp(0., 1.);
                let p = add_point(&points, tick, value);
                let row = automation_row(t, tick, value, p.shape);
                self.edit(EditCommand::Event {
                    edit: EventEdit::Insert {
                        seq,
                        lane,
                        events: vec![row],
                    },
                })
            }
            (Tool::Eraser, LaneHit::Point(i)) => {
                let Some(id) = id_at(i) else {
                    return false;
                };
                self.edit(EditCommand::Event {
                    edit: EventEdit::Delete { events: vec![id] },
                })
            }
            _ => false,
        }
    }

    /// The pointer moved to `to` during a drag on lane `slot` of track
    /// `lane` that began with `press`. The first call starts the drag:
    /// the Arrow on a point moves the selected points (the pressed one is
    /// selected first), on a segment moves both its ends, with Option on
    /// a segment bends it (a lane that cannot curve does nothing), and on
    /// empty space draws a rubber band; the Pencil draws freehand and the
    /// Eraser sweeps. Nothing is sent before release. On a locked track
    /// only the rubber band draws. A drag whose track hid or was locked
    /// meanwhile does nothing more, even once the track is back.
    pub fn lane_drag(
        &mut self,
        seq: u64,
        lane: u64,
        slot: usize,
        press: LanePress,
        to: (f32, f32),
        view: &LaneView,
    ) {
        let same =
            self.arrange_lanes.drag.as_ref().is_some_and(|d| {
                (d.seq, d.lane, d.slot) == (seq, lane, slot) && d.from == press.from
            });
        let drag = if same {
            self.arrange_lanes.drag.take()
        } else {
            self.start_lane_drag(seq, lane, slot, press, view)
        };
        let Some(mut d) = drag else {
            self.arrange_lanes.drag = None;
            return;
        };
        if self.lane_hidden(seq, lane) || self.lane_drag_refused(seq, lane, &d.kind) {
            d.kind = LaneDragKind::Nothing;
        }
        d.to = to;
        let snap = self.layout().snap;
        follow(&mut d, view, &snap, &self.lane_meter(seq));
        self.arrange_lanes.drag = Some(d);
    }

    /// The pointer went up at `to`: the drag's one edit (one undo step),
    /// or the rubber band's selection. Whether the document changed.
    pub fn lane_release(&mut self, to: (f32, f32), view: &LaneView) -> bool {
        let Some(d) = self.arrange_lanes.drag.take() else {
            return false;
        };
        if self.lane_hidden(d.seq, d.lane) {
            return false;
        }
        let (seq, lane, t) = (d.seq, d.lane, d.target);
        let changed = self.lane_released(d, to, view);
        self.use_lane(seq, lane, t);
        changed
    }

    fn lane_released(&mut self, mut d: LaneDrag, to: (f32, f32), view: &LaneView) -> bool {
        d.to = to;
        let snap = self.layout().snap;
        let meter = self.lane_meter(d.seq);
        follow(&mut d, view, &snap, &meter);
        let (seq, lane, t) = (d.seq, d.lane, d.target);
        match d.kind {
            LaneDragKind::Move { ids, dt, dv, .. } => self.lane_move(seq, lane, &ids, dt, dv),
            LaneDragKind::Shift { seg, dv } => {
                if dv == 0. {
                    return false;
                }
                let points = self.stored_points(seq, lane, t);
                let events = self.lane_events(seq, lane);
                let cmds: Vec<EditCommand> = shift_segment(&points, seg, dv, 0., 1.)
                    .into_iter()
                    .filter_map(|(i, v)| {
                        // An end past the last point does not exist.
                        let id = points.get(i)?.id?;
                        let e = events.iter().find(|e| e.id == id)?;
                        Some(replace(e, e.tick, v))
                    })
                    .collect();
                !cmds.is_empty() && self.edit_all(cmds, "Move Segment")
            }
            LaneDragKind::Bend {
                id, start, shape, ..
            } => shape != start && self.edit(set_shape_command(vec![id], shape)),
            LaneDragKind::Band { add } => {
                // The start is the tick and value pressed: an auto-scroll
                // since then does not move it.
                let ((t0, v0), t1, v1) = (d.press, view.axis.tick_at(to.0), view.value_at(to.1));
                let ticks = t0.min(t1)..=t0.max(t1);
                let values = v0.min(v1)..=v0.max(v1);
                let inside: Vec<u64> = self
                    .stored_points(seq, lane, t)
                    .iter()
                    .filter(|p| ticks.contains(&p.tick) && values.contains(&p.value))
                    .filter_map(|p| p.id)
                    .collect();
                self.pick_points(seq, lane, &inside, add);
                false
            }
            LaneDragKind::Draw { points } => self.lane_draw(seq, lane, t, &points),
            LaneDragKind::Erase => {
                let (a, b) = (d.press.0, view.axis.tick_at(to.0));
                let Some(cmd) = erase_command(StripLane::Automation(t), a.max(0), b.max(0)) else {
                    return false;
                };
                self.lane_focus(seq, lane);
                self.edit(cmd)
            }
            LaneDragKind::Nothing => false,
        }
    }

    /// The drag's track may have hidden, or been locked, which the status
    /// line says: its drag then does nothing more (kept, so that the held
    /// press does not begin another). A rubber band goes on under a lock.
    pub(crate) fn drop_stopped_lane_drag(&mut self) {
        let Some(mut d) = self.arrange_lanes.drag.take() else {
            return;
        };
        if self.lane_hidden(d.seq, d.lane) || self.lane_drag_refused(d.seq, d.lane, &d.kind) {
            d.kind = LaneDragKind::Nothing;
        }
        self.arrange_lanes.drag = Some(d);
    }

    /// Whether a drag of `kind` would edit track `lane`, which is locked:
    /// the status line then says so.
    fn lane_drag_refused(&mut self, seq: u64, lane: u64, kind: &LaneDragKind) -> bool {
        !matches!(kind, LaneDragKind::Band { .. } | LaneDragKind::Nothing)
            && self.refuse_locked(&[(seq, lane)])
    }

    /// Escape: the drag goes, nothing sent.
    pub fn lane_cancel(&mut self) {
        self.arrange_lanes.drag = None;
    }

    /// The shape menu of lane `slot`'s segment at tick `at` (from one point
    /// up to, not including, the next); `None` outside every segment.
    /// Disabled on a lane that cannot curve.
    pub fn lane_shape_menu(&self, seq: u64, lane: u64, slot: usize, at: i64) -> Option<ShapeMenu> {
        let t = self.lane_target(seq, lane, slot)?;
        let p = self.lane_segment(seq, lane, t, at)?;
        Some(shape_menu(p.shape, self.lane_can_curve(t)))
    }

    /// Gives lane `slot`'s segment at tick `at` the shape `shape`: one undo
    /// step. Whether it changed the document (false: no segment, a lane
    /// that cannot curve, no change or a refusal).
    pub fn lane_set_shape(
        &mut self,
        seq: u64,
        lane: u64,
        slot: usize,
        at: i64,
        shape: SegmentShapeRow,
    ) -> bool {
        let Some(t) = self.lane_target(seq, lane, slot) else {
            return false;
        };
        let Some(p) = self.lane_segment(seq, lane, t, at) else {
            return false;
        };
        let Some(id) = p.id else {
            return false;
        };
        if !self.lane_can_curve(t) || p.shape == shape {
            return false;
        }
        self.edit(set_shape_command(vec![id], shape))
    }

    /// The target lane `slot` of track `lane` shows; none while the track
    /// is hidden, so no press or menu acts on it.
    fn lane_target(&self, seq: u64, lane: u64, slot: usize) -> Option<AutomationTargetRow> {
        if self.lane_hidden(seq, lane) {
            return None;
        }
        self.arrange_lanes(seq, lane).get(slot).copied()
    }

    /// `t`'s points on track `lane`, as stored.
    fn stored_points(&self, seq: u64, lane: u64, t: AutomationTargetRow) -> Vec<LanePoint> {
        automation_points(&self.lane_events(seq, lane), t)
    }

    /// `t`'s points as its lane draws them: a switch and a stepped
    /// parameter hold each value until the next, whatever shape is stored.
    fn shown_points(&self, seq: u64, lane: u64, t: AutomationTargetRow) -> Vec<LanePoint> {
        let mut points = self.stored_points(seq, lane, t);
        let ramps = matches!(t, AutomationTargetRow::VelocityScale { .. });
        if !ramps && !self.lane_can_curve(t) {
            for p in &mut points {
                p.shape = SegmentShapeRow::Hold;
            }
        }
        points
    }

    /// The first point of the segment of `t` at tick `at`.
    fn lane_segment(
        &self,
        seq: u64,
        lane: u64,
        t: AutomationTargetRow,
        at: i64,
    ) -> Option<LanePoint> {
        let points = self.stored_points(seq, lane, t);
        points
            .windows(2)
            .find(|w| w[0].tick <= at && at < w[1].tick)
            .map(|w| w[0])
    }

    /// Whether `t`'s segments may curve (a stepped parameter may not).
    fn lane_can_curve(&self, t: AutomationTargetRow) -> bool {
        let stepped = match t {
            AutomationTargetRow::PluginParam { slot, param } => self
                .automation_targets()
                .names
                .param(slot, param)
                .is_some_and(|p| p.stepped),
            _ => false,
        };
        can_curve(Some(t), stepped)
    }

    fn lane_meter(&self, seq: u64) -> Vec<vizdaw_ffi::events::MeterEntryRow> {
        self.sequence_info(seq)
            .map(|i| i.meter.clone())
            .unwrap_or_default()
    }

    /// `tick` on the arrange snap.
    fn lane_snap(&self, seq: u64, tick: i64) -> i64 {
        let snap = self.layout().snap;
        snap.apply(tick, &self.lane_meter(seq))
    }

    /// The drag `press` begins on lane `slot` of track `lane`, shown in
    /// `view` at the press.
    fn start_lane_drag(
        &mut self,
        seq: u64,
        lane: u64,
        slot: usize,
        press: LanePress,
        view: &LaneView,
    ) -> Option<LaneDrag> {
        let t = self.lane_target(seq, lane, slot)?;
        let points = self.stored_points(seq, lane, t);
        // The Split tool acts as the Arrow on a lane.
        let kind = match (press.tool, press.hit) {
            (Tool::Arrow | Tool::Split, LaneHit::Point(i)) => {
                let p = points.get(i)?;
                let id = p.id?;
                if !self.is_event_selected(id) {
                    self.pick_points(seq, lane, &[id], press.modifiers.shift);
                }
                let moved: Vec<&LanePoint> = points
                    .iter()
                    .filter(|q| q.id.is_some_and(|id| self.is_event_selected(id)))
                    .collect();
                LaneDragKind::Move {
                    anchor: p.tick,
                    earliest: moved.iter().map(|q| q.tick).min().unwrap_or(p.tick),
                    ids: moved.iter().filter_map(|q| q.id).collect(),
                    dt: 0,
                    dv: 0.,
                }
            }
            (Tool::Arrow | Tool::Split, LaneHit::Segment(i)) => {
                // Both ends must exist.
                points.get(i + 1)?;
                let p = points[i];
                if !press.modifiers.option {
                    LaneDragKind::Shift { seg: i, dv: 0. }
                } else if self.lane_can_curve(t) {
                    LaneDragKind::Bend {
                        seg: i,
                        id: p.id?,
                        start: p.shape,
                        shape: p.shape,
                    }
                } else {
                    LaneDragKind::Nothing
                }
            }
            (Tool::Arrow | Tool::Split, LaneHit::Empty { .. }) => LaneDragKind::Band {
                add: press.modifiers.shift,
            },
            (Tool::Pencil, _) => LaneDragKind::Draw { points: vec![] },
            (Tool::Eraser, _) => LaneDragKind::Erase,
        };
        // Kept as a drag that does nothing, so that the held press does
        // not begin another.
        let kind = if self.lane_drag_refused(seq, lane, &kind) {
            LaneDragKind::Nothing
        } else {
            kind
        };
        Some(LaneDrag {
            seq,
            lane,
            slot,
            target: t,
            from: press.from,
            to: press.from,
            press: (view.axis.tick_at(press.from.0), view.value_at(press.from.1)),
            shown_from: press.from,
            kind,
        })
    }

    /// Moves events `ids` of track `lane` by `dt` ticks and `dv` (values
    /// kept in 0 to 1, ticks not before 0): one undo step. Each event keeps
    /// its own shape, so after a move past a neighbour every segment's
    /// shape is still the one of the point that starts it.
    fn lane_move(&mut self, seq: u64, lane: u64, ids: &[u64], dt: i64, dv: f64) -> bool {
        if dt == 0 && dv == 0. {
            return false;
        }
        let events = self.lane_events(seq, lane);
        let cmds: Vec<EditCommand> = events
            .iter()
            .filter(|e| ids.contains(&e.id))
            .filter_map(|e| {
                let a = e.automation?;
                let tick = e.tick.saturating_add(dt).max(0);
                Some(replace(e, tick, (a.value + dv).clamp(0., 1.)))
            })
            .collect();
        !cmds.is_empty() && self.edit_all(cmds, "Move Points")
    }

    /// The Pencil's freehand line through `drawn` on `t`: one undo step.
    fn lane_draw(
        &mut self,
        seq: u64,
        lane: u64,
        t: AutomationTargetRow,
        drawn: &[(i64, f64)],
    ) -> bool {
        let stroke: Vec<StripPoint> = drawn
            .iter()
            .map(|&(tick, v)| StripPoint {
                tick: tick.max(0),
                value: v32(v.clamp(0., 1.)),
            })
            .collect();
        let points = free_points(&stroke);
        let (Some(first), Some(last)) = (points.first().copied(), points.last().copied()) else {
            return false;
        };
        let line = LineRow {
            from: first.tick,
            to: last.tick,
            start: first.value,
            end: last.value,
            step: self.strip_settings().step.max(1),
            shape: LineShapeRow::Free { points },
        };
        self.lane_focus(seq, lane);
        self.edit(line_command(
            StripLane::Automation(t),
            LineOpRow::Draw,
            line,
            false,
        ))
    }

    /// A line or an erase works on the selection's tracks: track `lane`
    /// becomes the selected track first (as a Strip Chart stroke does).
    fn lane_focus(&mut self, seq: u64, lane: u64) {
        let r = LaneRef { seq, lane };
        let sel = self.selection().clone();
        if sel.lanes != [r] {
            self.set_selection(SelectionRow {
                time_range: sel.time_range,
                lanes: vec![r],
                events: sel.events,
            });
        }
    }
}
