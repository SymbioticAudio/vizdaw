//! The audio region strip between the notes and the expression pane (Swift
//! `RegionStripLayout`, `E/RegionStrip.swift`): lines, rectangles, hits and
//! the move target. Pure; the canvas is the GPUI crate's.

use std::collections::HashMap;

use std::time::Instant;

use vizdaw_ffi::ImportTargetRow;
use vizdaw_ffi::StripKindRow;
use vizdaw_ffi::StripRow;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};

use super::NoteDrag;
use crate::arrangement::{MachineEvent, Modifiers, Point, Rect, TimeAxis, ToolMachine};
use crate::audio_editor::handles::{self, RegionHandle};
use crate::document::DocumentModel;
use crate::drop_import::drop_tick;
use crate::editor::{DetailSlot, GESTURE_OPEN, Snap, Tool};
use crate::region_handles::{HandleDrag, RegionHandleHit};
use crate::select_modify::GestureOrigin;
use crate::track_routing::NO_OUTPUT;

/// One line's height (`E/RegionStrip.swift:35`).
pub const ROW_HEIGHT: f32 = 22.;
/// The side column's width (`E/PianoRollContainer.swift:24`).
pub const SIDE: f32 = 64.;
/// Shown when a line's output has no mixer strip (`M/PianoRollModel.swift:154`).
pub const NO_STRIP_MESSAGE: &str = "This output has no mixer strip.";
/// The drag's undo step (`E/RegionStripView.swift:249`).
pub const MOVE_REGION: &str = "Move Region";
/// The strip's accessibility group (`E/RegionStripView.swift:346`).
pub const GROUP: &str = "Audio Regions";
/// The pane's audio label (`S/PianoRollPane.swift:70`).
pub const AUDIO: &str = "Audio";

/// A region and the lane it is on.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionItem {
    pub lane: LaneRef,
    pub row: EventRow,
}

/// One output path's line: its regions in time order.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionLine {
    pub output: Option<u64>,
    pub title: String,
    pub items: Vec<RegionItem>,
}

/// What a point on the strip is over.
// A hit is made once per pointer event; the brief fixes `Region(RegionItem)`.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum RegionHit {
    /// A region's handle: found by [`handle_hit`] before [`hit`], which
    /// never returns it.
    Handle(Box<RegionHandleHit>),
    Mute(u64),
    Solo(u64),
    Region(RegionItem),
    None,
}

/// A lane's regions and its output path, as [`lines`] takes them.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionLane {
    pub lane: LaneRef,
    pub output: Option<u64>,
    pub regions: Vec<EventRow>,
}

/// One line per output path of the lanes that hold regions, in first-seen
/// order, then "No Output"; each line's regions in time order (`:42-60`).
pub fn lines(lanes: &[RegionLane], names: &HashMap<u64, String>) -> Vec<RegionLine> {
    let mut out: Vec<RegionLine> = Vec::new();
    let mut loose: Vec<RegionItem> = Vec::new();
    for l in lanes.iter().filter(|l| !l.regions.is_empty()) {
        let items = l.regions.iter().map(|r| RegionItem {
            lane: l.lane,
            row: r.clone(),
        });
        match l.output {
            None => loose.extend(items),
            Some(o) => match out.iter_mut().find(|x| x.output == Some(o)) {
                Some(line) => line.items.extend(items),
                None => out.push(RegionLine {
                    output: Some(o),
                    title: names
                        .get(&o)
                        .cloned()
                        .unwrap_or_else(|| format!("Output {o}")),
                    items: items.collect(),
                }),
            },
        }
    }
    if !loose.is_empty() {
        out.push(RegionLine {
            output: None,
            title: NO_OUTPUT.to_owned(),
            items: loose,
        });
    }
    for line in &mut out {
        line.items.sort_by_key(|i| i.row.tick);
    }
    out
}

/// The strip's height (`:62`).
pub fn height(lines: usize) -> f32 {
    if lines == 0 {
        0.
    } else {
        lines as f32 * ROW_HEIGHT + 1.
    }
}

fn top(line: usize) -> f32 {
    line as f32 * ROW_HEIGHT
}

/// A region's rectangle on `line` (`:66-70`).
pub fn rect(r: &EventRow, line: usize, axis: &TimeAxis) -> Rect {
    Rect {
        x: SIDE + axis.x(r.tick),
        y: top(line) + 2.,
        width: axis.width_of_ticks(r.duration).max(3.),
        height: ROW_HEIGHT - 4.,
    }
}

/// True when a region of `line` (at `index`) covers `title`: the title is
/// then left out, never drawn over the region (`:75-79`).
pub fn title_covered(title: Rect, line: &RegionLine, index: usize, axis: &TimeAxis) -> bool {
    line.items
        .iter()
        .any(|i| rect(&i.row, index, axis).intersects(&title))
}

/// The line's mute button (`:81`).
pub fn mute_rect(line: usize) -> Rect {
    Rect {
        x: 4.,
        y: top(line) + 3.,
        width: 18.,
        height: 16.,
    }
}

/// The line's solo button (`:82`).
pub fn solo_rect(line: usize) -> Rect {
    Rect {
        x: 24.,
        ..mute_rect(line)
    }
}

/// What is under `p` (`:84-99`).
pub fn hit(p: Point, lines: &[RegionLine], axis: &TimeAxis) -> RegionHit {
    if !(p.y.is_finite() && p.x.is_finite()) || p.y < 0. {
        return RegionHit::None;
    }
    let i = (p.y / ROW_HEIGHT).floor() as usize;
    let Some(line) = lines.get(i) else {
        return RegionHit::None;
    };
    if p.x < SIDE {
        let Some(o) = line.output else {
            return RegionHit::None;
        };
        if mute_rect(i).contains(p) {
            return RegionHit::Mute(o);
        }
        if solo_rect(i).contains(p) {
            return RegionHit::Solo(o);
        }
        return RegionHit::None;
    }
    match line
        .items
        .iter()
        .rev()
        .find(|it| rect(&it.row, i, axis).contains(p))
    {
        Some(item) => RegionHit::Region(item.clone()),
        None => RegionHit::None,
    }
}

/// The lane of the region under `p`: where a drop there goes
/// (`E/RegionStrip.swift:102-105`).
pub fn drop_lane(p: Point, lines: &[RegionLine], axis: &TimeAxis) -> Option<LaneRef> {
    match hit(p, lines, axis) {
        RegionHit::Region(item) => Some(item.lane),
        _ => None,
    }
}

/// A region handle under `p`, if any; checked before [`hit`], with the
/// Arrow (`E/RegionStrip.swift:108-117`).
pub fn handle_hit(p: Point, lines: &[RegionLine], axis: &TimeAxis) -> Option<RegionHandleHit> {
    if p.x < SIDE || !p.y.is_finite() || p.y < -2. {
        return None;
    }
    let i = ((p.y / ROW_HEIGHT).floor().max(0.)) as usize;
    lines.get(i)?.items.iter().rev().find_map(|item| {
        let rect = rect(&item.row, i, axis);
        let handle = handles::hit(p, &item.row, rect)?;
        Some(RegionHandleHit {
            lane: item.lane,
            row: item.row.clone(),
            handle,
            rect,
        })
    })
}

/// The fade area under `p` (a region's lane, row and which fade), for its
/// shape menu: the tool does not matter (`E/RegionStripView.swift:
/// 308-322`).
pub fn fade_area_hit(
    p: Point,
    lines: &[RegionLine],
    axis: &TimeAxis,
) -> Option<(LaneRef, EventRow, RegionHandle)> {
    if p.x < SIDE || !p.y.is_finite() || p.y < 0. {
        return None;
    }
    let i = (p.y / ROW_HEIGHT).floor() as usize;
    lines.get(i)?.items.iter().rev().find_map(|item| {
        let handle = handles::fade_area(p, &item.row, rect(&item.row, i, axis))?;
        Some((item.lane, item.row.clone(), handle))
    })
}

/// A region drag's full target: its start snapped (`None`: no change)
/// (`:120-125`).
pub fn move_command(
    item: &RegionItem,
    raw_ticks: i64,
    snap: &Snap,
    meter: &[MeterEntryRow],
) -> Option<EditCommand> {
    let delta = NoteDrag::time_delta(raw_ticks, item.row.tick, snap, meter);
    (delta != 0).then(|| EditCommand::Event {
        edit: EventEdit::Move {
            events: vec![item.row.id],
            delta,
            to_lane: None,
        },
    })
}

/// A strip's label; offline strips say so (`E/RegionDrawing.swift:221-223`).
pub fn strip_label(name: &str, offline: bool) -> String {
    match (offline, name.is_empty()) {
        (false, _) => name.to_owned(),
        (true, true) => "Offline".to_owned(),
        (true, false) => format!("{name} \u{2014} Offline"),
    }
}

/// The strip's frame for one pointer event: the time axis and the lines
/// as drawn, in strip points (x includes the side column, y runs from the
/// strip's top).
#[derive(Debug, Clone, PartialEq)]
pub struct StripFrame {
    pub axis: TimeAxis,
    pub lines: Vec<RegionLine>,
}

/// A region move in progress: the region, the tick it was pressed at and
/// the gesture it opened.
#[derive(Debug, Clone, PartialEq)]
struct StripMove {
    item: RegionItem,
    start_tick: i64,
    serial: Option<u64>,
}

/// The strip's pointer state: the tool machine and the move in progress.
#[derive(Debug, Clone, Default)]
pub struct StripPointer {
    machine: ToolMachine<RegionHit>,
    moving: Option<StripMove>,
    /// The region handle drag in progress.
    handle: Option<HandleDrag>,
}

impl StripPointer {
    /// A press is held (not yet released or cancelled).
    pub fn pressing(&self) -> bool {
        !matches!(self.machine.phase(), crate::arrangement::Phase::Idle)
    }

    /// A region move is open.
    pub fn moving(&self) -> bool {
        self.moving.is_some()
    }

    /// The gain drag's readout and where it shows (strip points): at the
    /// pointer +12, 18 above, never above the strip. The strip shows none
    /// for a fade or crossfade (`E/RegionStripView.swift:296-298`).
    pub fn readout(&self) -> Option<(String, Point)> {
        let d = self.handle.as_ref()?;
        if d.handle() != RegionHandle::Gain {
            return None;
        }
        let at = d.at();
        Some((
            d.readout()?,
            Point {
                x: at.x + 12.,
                y: (at.y - 18.).max(0.),
            },
        ))
    }
}

impl DocumentModel {
    /// Files dropped on `slot`'s strip at `at` (strip points): into the
    /// track of the region under it, else the roll's edit track when it is
    /// the slot's sequence's (else new tracks), at the snapped time; MIDI
    /// files import as MIDI (`E/RegionStripView.swift:63`, `drop`). False
    /// when there are no paths or `slot` shows no roll.
    pub fn drop_on_strip_in(
        &mut self,
        slot: DetailSlot,
        paths: Vec<String>,
        at: Point,
        f: &StripFrame,
    ) -> bool {
        if paths.is_empty() {
            return false;
        }
        let Some(seq) = self
            .piano_roll_in(slot)
            .and(self.detail_in(slot))
            .map(|d| d.target.seq())
        else {
            return false;
        };
        let aimed = drop_lane(at, &f.lines, &f.axis);
        let tick = drop_tick(
            f.axis.tick_at(at.x - SIDE),
            &self.layout().snap,
            &self.roll_meter(slot),
        );
        let on = |l: Option<LaneRef>| ImportTargetRow {
            seq,
            lane: l.filter(|l| l.seq == seq).map(|l| l.lane),
            tick,
        };
        // Off a region's line the roll's edit track is only selected: a
        // file of another kind goes on a new track (slice s88 Task 14a).
        match aimed {
            Some(_) => self.import_dropped(paths, on(aimed)),
            None => {
                let target = on(self.roll_edit_lane_in(slot));
                self.import_dropped_on_selected(paths, target);
            }
        }
        true
    }

    /// The shown tracks with their output path and audio regions
    /// (`M/PianoRollModel.swift:136-138`); events are the cached reads.
    pub fn roll_region_lanes_in(&self, slot: DetailSlot) -> Vec<RegionLane> {
        self.roll_lane_notes_in(slot)
            .iter()
            .map(|l| RegionLane {
                lane: l.lane,
                output: self.roll_row(l.lane).and_then(|r| r.audio_out),
                regions: self
                    .lane_events_read(l.lane.seq, l.lane.lane)
                    .rows
                    .iter()
                    .filter(|e| e.kind == EventKindRow::AudioRegion)
                    .cloned()
                    .collect(),
            })
            .collect()
    }

    /// The mixer's audio-path strips by path; empty while no mixer is
    /// made, and never makes one (`:142-151`).
    pub fn roll_output_strips(&self) -> HashMap<u64, StripRow> {
        self.mixer()
            .map(|m| {
                m.strips()
                    .filter_map(|s| match s.kind {
                        StripKindRow::AudioPath { path } => Some((path, s.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// [`lines`] over `slot`'s region lanes, named by their strips, else
    /// by the first track's output name.
    pub fn roll_region_lines_in(&self, slot: DetailSlot) -> Vec<RegionLine> {
        let lanes = self.roll_region_lanes_in(slot);
        let strips = self.roll_output_strips();
        let mut names: HashMap<u64, String> =
            strips.iter().map(|(o, s)| (*o, s.name.clone())).collect();
        for l in &lanes {
            let Some(o) = l.output else { continue };
            if names.contains_key(&o) {
                continue;
            }
            if let Some(n) = self.roll_row(l.lane).and_then(|r| r.audio_out_name) {
                names.insert(o, n);
            }
        }
        lines(&lanes, &names)
    }

    /// Mutes or unmutes the output path's strip (`:156-190`).
    pub fn set_output_mute(&mut self, output: u64, on: bool) {
        self.click_output(output, on, false);
    }

    /// Solos or unsolos the output path's strip.
    pub fn set_output_solo(&mut self, output: u64, on: bool) {
        self.click_output(output, on, true);
    }

    /// M or S as the mixer's click gesture, so a strip that writes records
    /// it; nothing while a drag is open.
    fn click_output(&mut self, output: u64, on: bool, solo: bool) {
        if self.gesture().is_some() {
            self.set_status(Some(GESTURE_OPEN.into()));
            return;
        }
        let clicked = self.with_mixer(|m, d| {
            let Some(s) = m
                .strips()
                .find(|s| matches!(s.kind, StripKindRow::AudioPath { path } if path == output))
            else {
                d.set_status(Some(NO_STRIP_MESSAGE.into()));
                return;
            };
            let (id, now) = (s.id, if solo { s.solo } else { s.mute });
            if now != on {
                let at = Instant::now();
                if solo {
                    m.toggle_solo(d, id, at);
                } else {
                    m.toggle_mute(d, id, at);
                }
            }
        });
        // No mixer: its own alert says why.
        let _ = clicked;
    }

    /// A press on the strip.
    pub fn strip_mouse_down_in(
        &mut self,
        slot: DetailSlot,
        p: &mut StripPointer,
        f: &StripFrame,
        at: Point,
        clicks: u32,
        m: Modifiers,
    ) {
        let handle = if self.tool().in_editor() == Tool::Arrow {
            handle_hit(at, &f.lines, &f.axis)
        } else {
            None
        };
        let hit = match handle {
            Some(h) => RegionHit::Handle(Box::new(h)),
            None => hit(at, &f.lines, &f.axis),
        };
        let events = p.machine.down(hit, at, clicks, m);
        self.region_strip_events(slot, p, f, &events);
    }

    /// The pointer moved with the button down.
    pub fn strip_mouse_drag_in(
        &mut self,
        slot: DetailSlot,
        p: &mut StripPointer,
        f: &StripFrame,
        to: Point,
        m: Modifiers,
    ) {
        let events = p.machine.drag(to, m);
        self.region_strip_events(slot, p, f, &events);
    }

    /// The release: a click, or the move's end.
    pub fn strip_mouse_up_in(
        &mut self,
        slot: DetailSlot,
        p: &mut StripPointer,
        f: &StripFrame,
        at: Point,
        m: Modifiers,
    ) {
        let events = p.machine.up(at, m);
        self.region_strip_events(slot, p, f, &events);
    }

    /// Escape, or the canvas leaving its window: the press is dropped and
    /// the move's gesture is aborted, only when it is the strip's own.
    /// True when anything was cancelled.
    pub fn strip_cancel_in(&mut self, _slot: DetailSlot, p: &mut StripPointer) -> bool {
        let pressed = p.pressing();
        p.machine.cancel();
        let handle = self.cancel_handle_drag(&mut p.handle);
        self.abort_strip_move(p) || handle || pressed
    }

    /// Aborts the move in progress (if its gesture is still the open one).
    fn abort_strip_move(&mut self, p: &mut StripPointer) -> bool {
        let Some(mv) = p.moving.take() else {
            return false;
        };
        if mv.serial.is_some() && self.gesture_serial() == mv.serial {
            self.cancel_gesture();
        }
        true
    }

    fn region_strip_events(
        &mut self,
        slot: DetailSlot,
        p: &mut StripPointer,
        f: &StripFrame,
        events: &[MachineEvent<RegionHit>],
    ) {
        self.handle_drag_events(&mut p.handle, events, |h| match h {
            RegionHit::Handle(h) => Some(&**h),
            _ => None,
        });
        for e in events {
            match e {
                MachineEvent::Click { hit, modifiers, .. } => {
                    self.strip_click(slot, hit, *modifiers);
                }
                MachineEvent::Begin { hit, from, .. } => {
                    if let RegionHit::Region(item) = hit {
                        let lane = vec![(item.lane.seq, item.lane.lane)];
                        if !self.refuse_locked(&lane)
                            && self.begin_gesture_from(
                                MOVE_REGION,
                                lane,
                                GestureOrigin::RegionStrip,
                            )
                        {
                            p.moving = Some(StripMove {
                                item: item.clone(),
                                start_tick: f.axis.tick_at(from.x - SIDE),
                                serial: self.gesture_serial(),
                            });
                        }
                    }
                }
                MachineEvent::Move { to, .. } => {
                    if let Some(c) = self.region_move_target(slot, p, f, *to) {
                        self.update_gesture(c);
                    }
                }
                MachineEvent::End { to, .. } => {
                    let target = self.region_move_target(slot, p, f, *to);
                    if let Some(c) = target {
                        self.end_gesture(c);
                    }
                    p.moving = None;
                }
                MachineEvent::Cancel => {
                    self.abort_strip_move(p);
                }
            }
        }
    }

    /// The move's full target at `to` (`Some(None)`: no change); `None`
    /// when there is no move of the strip's own open.
    fn region_move_target(
        &self,
        slot: DetailSlot,
        p: &StripPointer,
        f: &StripFrame,
        to: Point,
    ) -> Option<Option<EditCommand>> {
        let mv = p.moving.as_ref()?;
        if mv.serial.is_none() || self.gesture_serial() != mv.serial {
            return None;
        }
        let raw = f.axis.tick_at(to.x - SIDE) - mv.start_tick;
        Some(move_command(
            &mv.item,
            raw,
            &self.layout().snap,
            &self.roll_meter(slot),
        ))
    }

    fn strip_click(&mut self, slot: DetailSlot, hit: &RegionHit, m: Modifiers) {
        match hit {
            RegionHit::Mute(o) => {
                let on = self.roll_output_strips().get(o).is_none_or(|s| !s.mute);
                self.set_output_mute(*o, on);
            }
            RegionHit::Solo(o) => {
                let on = self.roll_output_strips().get(o).is_none_or(|s| !s.solo);
                self.set_output_solo(*o, on);
            }
            RegionHit::Handle(h) => {
                if !self.reset_gain_click(h, m) {
                    self.roll_select_in(slot, &[(h.lane, h.row.id)], m.shift);
                }
            }
            RegionHit::Region(item) => {
                self.roll_select_in(slot, &[(item.lane, item.row.id)], m.shift);
            }
            RegionHit::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use vizdaw_ffi::selection::TickRange;

    use super::*;
    use crate::editor::{DetailEditorKind, EditorTarget};
    use crate::region_waves::RegionWant;
    use crate::testing::region_out_fake;

    /// Closing a roll drops its own waveform cache and nothing else: the
    /// arrangement's and another roll's are kept.
    #[test]
    fn closing_a_roll_drops_only_its_waveform_cache() {
        let mut m = DocumentModel::new(Arc::new(region_out_fake())).unwrap();
        m.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::PianoRoll),
        );
        let region = m
            .roll_region_lanes_in(DetailSlot::Pane)
            .into_iter()
            .find_map(|l| l.regions.into_iter().next())
            .expect("a region");
        let want = RegionWant {
            region: region.clone(),
            visible: TickRange {
                start: 0,
                end: 61_440,
            },
            width: 640.,
        };
        let other = DetailSlot::Window(
            m.tear_off(DetailEditorKind::PianoRoll)
                .expect("a torn window"),
        );
        m.want_region_waves(96., std::slice::from_ref(&want));
        m.want_roll_region_waves(DetailSlot::Pane, 96., std::slice::from_ref(&want));
        m.want_roll_region_waves(other, 96., std::slice::from_ref(&want));
        let replies = m
            .take_wave_reads()
            .into_iter()
            .map(|r| r.run())
            .collect::<Vec<_>>();
        assert_eq!(replies.len(), 3, "one read per view");
        assert!(m.land_waves(replies));
        let media = m.media_rows();
        let held = |m: &DocumentModel, slot: Option<DetailSlot>| {
            let look = match slot {
                None => m.region_wave_in(&region, &media, 96.),
                Some(s) => m.roll_region_wave_in(s, &region, &media, 96.),
            };
            look.held.is_some()
        };
        assert!(held(&m, None) && held(&m, Some(DetailSlot::Pane)) && held(&m, Some(other)));
        m.waves.drop_roll(DetailSlot::Pane);
        assert!(!held(&m, Some(DetailSlot::Pane)), "its cache is gone");
        assert!(held(&m, None), "the arrangement's is kept");
        assert!(held(&m, Some(other)), "another roll's is kept");
    }

    /// A late ask for a torn window already closed makes no cache, and
    /// so no read.
    #[test]
    fn a_closed_windows_late_ask_does_not_remake_its_cache() {
        let mut m = DocumentModel::new(Arc::new(region_out_fake())).unwrap();
        m.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::PianoRoll),
        );
        let region = m
            .roll_region_lanes_in(DetailSlot::Pane)
            .into_iter()
            .find_map(|l| l.regions.into_iter().next())
            .expect("a region");
        let want = RegionWant {
            region,
            visible: TickRange {
                start: 0,
                end: 61_440,
            },
            width: 640.,
        };
        let id = m.tear_off(DetailEditorKind::PianoRoll).expect("a window");
        let slot = DetailSlot::Window(id);
        assert_eq!(
            m.want_roll_region_waves(slot, 96., std::slice::from_ref(&want)),
            1,
            "an open window asks"
        );
        m.close_window(id);
        m.take_wave_reads();
        assert_eq!(
            m.want_roll_region_waves(slot, 96., std::slice::from_ref(&want)),
            0
        );
        assert!(
            m.take_wave_reads().is_empty(),
            "no read for a closed window"
        );
    }
}
