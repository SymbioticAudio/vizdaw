//! The looper's commands on a document (looper design, "Commands"). A
//! panel's control names its looper and its loop. A key or a pedal names
//! neither: it acts on the [`ActiveLooper`], and on the loop pressed last
//! there. Presses reach the engine with the time they were made at.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use core_control::error::ControlError;
use core_control::registry::ArgValue;
use core_dsp::looper::{LoopId, LoopState, Press};
use core_model::ids::PluginInstanceId;
use serde_json::{Value, json};
use vizdaw_ffi::looper::{LoopOutputRow, LooperRow, ON_MASTER, ToTrackReport};
use vizdaw_ffi::{JobKindRow, VizError};

use super::{
    LOOPER_FAILED, Loop, LooperCommand, NEW_BUS, is_looper, number, output_args, output_name,
    stop_name, unit_name,
};
use crate::alerts::AlertItem;
use crate::commands::{Ran, check_names, from_viz, ran, unavailable};
use crate::document::{DocumentModel, Versioned, read_at};
use crate::editor::GESTURE_OPEN;
use crate::mixer::MixerMath;
use crate::session::DocSession;

/// The notice when a song has several loopers and none was used yet.
pub const CHOOSE_FIRST: &str = "Choose a looper first";
/// The notice when a song has none.
pub const NO_LOOPER: &str = "The song has no looper.";
/// The undo step of a level that was dragged, as the core names the change.
const CHANGE: &str = "Change Looper";

/// Which looper, and which of its loops, a key or a pedal acts on.
#[derive(Debug, Default)]
pub struct ActiveLooper {
    touched: Option<PluginInstanceId>,
    /// The loop pressed last on each looper.
    pressed: HashMap<PluginInstanceId, LoopId>,
}

impl ActiveLooper {
    /// The looper used last, if it is among `loopers`; else the only one.
    pub fn resolve(&self, loopers: &[PluginInstanceId]) -> Option<PluginInstanceId> {
        let touched = self.touched.filter(|t| loopers.contains(t));
        touched.or(match loopers {
            [only] => Some(*only),
            _ => None,
        })
    }

    /// `looper` is the one used last.
    pub fn touch(&mut self, looper: PluginInstanceId) {
        self.touched = Some(looper);
    }

    /// The loop pressed last on `looper`: Loop 1 until one was.
    pub fn loop_of(&self, looper: PluginInstanceId) -> LoopId {
        self.pressed.get(&looper).copied().unwrap_or(LoopId::One)
    }

    fn press(&mut self, looper: PluginInstanceId, id: LoopId) {
        self.pressed.insert(looper, id);
    }
}

/// A looper in the song.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LooperPlace {
    pub slot: u64,
    pub strip: String,
}

/// What a document keeps for its loopers.
#[derive(Default)]
pub(crate) struct Loopers {
    active: ActiveLooper,
    /// The song's loopers, at the version they were read at.
    read: Mutex<HashMap<(), Versioned<LooperPlace>>>,
    drag: Drag,
}

/// The edit a dragged level holds open.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Drag {
    #[default]
    None,
    /// For a loop of this looper.
    Open(PluginInstanceId),
    /// Its end met a busy core: the tick tries again.
    Ending,
}

/// The host clock's time of `at`.
pub fn host_ns(at: Instant) -> u64 {
    let ago = u64::try_from(at.elapsed().as_nanos()).unwrap_or(u64::MAX);
    // 0 would mean now.
    vizdaw_ffi::clock::now_ns().saturating_sub(ago).max(1)
}

/// Whether `id` is one of the looper's commands.
pub fn is_command(id: &str) -> bool {
    core_control::looper::IDS.contains(&id)
}

/// Runs a panel's `command` on `doc`; a refusal is an alert.
pub fn run(command: &LooperCommand, doc: &mut DocumentModel) {
    // `mixer.new_bus` here is the panel's own form, with `slot` and `loop`; it
    // must not reach the registered command, which would route no loop.
    let result = if is_command(command.id) || command.id == NEW_BUS {
        if let Some(slot) = slot_in(&command.args) {
            doc.loopers.active.touch(slot);
        }
        let result = if command.id == NEW_BUS {
            new_bus(&command.args, doc)
        } else if command.more {
            drag_to(command, doc)
        } else {
            perform(command.id, &command.args, host_ns(command.at), doc)
        };
        if result.is_ok() {
            doc.pressed_by_hand(command.id);
        }
        result.map(|_| ())
    } else {
        doc.end_looper_drag();
        crate::commands::run(command.id, &command.args, doc).map(|_| ())
    };
    if let Err(e) = result {
        doc.alert = Some(AlertItem::new(LOOPER_FAILED, e.message));
    }
}

/// Makes a bus, named as the Send menu names one, and sends the loop there:
/// one undo step.
fn new_bus(args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    doc.end_looper_drag();
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let bad = || ControlError::params(NEW_BUS, "give `slot` and `loop`");
    let slot = slot_in(args).ok_or_else(bad)?;
    let loop_ = args.iter().find_map(|(name, v)| match v {
        ArgValue::Int(1) if name == "loop" => Some(0),
        ArgValue::Int(2) if name == "loop" => Some(1),
        _ => None,
    });
    let loop_ = loop_.ok_or_else(bad)?;
    let mixer = doc.session().mixer().map_err(|e| from_viz(&e))?;
    let name = MixerMath::next_bus_name(&mixer.buses);
    let result = doc.session().new_bus_for_loop(slot.0, loop_, &name);
    doc.apply_result(result).map_err(|e| from_viz(&e))?;
    Ok(ran(doc))
}

/// Runs `id` for a key or a pedal on the active looper, pressed at
/// `host_time_ns` (none: now). It is the one used last from then on. A
/// refusal is the status line, and is returned.
pub fn run_key(
    id: &str,
    host_time_ns: Option<u64>,
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let result = perform(id, &[], host_time_ns.unwrap_or(0), doc);
    match &result {
        Ok(_) => {
            if let Some(slot) = doc.active_looper() {
                doc.loopers.active.touch(slot);
            }
            doc.pressed_by_hand(id);
        }
        Err(e) => doc.set_status(Some(e.message.clone())),
    }
    result
}

/// Runs `id` for Co-Producer and the control channel. The active looper, and
/// its loop, stay the ones that the hands used last.
pub(crate) fn run_command(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    perform(id, args, 0, doc)
}

fn state_name(s: LoopState) -> &'static str {
    match s {
        LoopState::Empty => "empty",
        LoopState::Waiting => "waiting to record",
        LoopState::Recording => "recording",
        LoopState::Finishing => "recording to its end",
        LoopState::Playing => "playing",
        LoopState::Overdubbing => "playing and recording a layer",
        LoopState::Ending => "stopping",
        LoopState::Stopped => "stopped",
    }
}

fn slot_in(args: &[(String, ArgValue)]) -> Option<PluginInstanceId> {
    args.iter().find_map(|(name, v)| match v {
        ArgValue::Int(i) if name == "slot" => u64::try_from(*i).ok().map(PluginInstanceId),
        _ => None,
    })
}

/// What To Track made, for the status line.
pub fn made_text(made: &ToTrackReport) -> String {
    let (n, copies) = (made.tracks.len(), made.copies);
    let name = format!("Loop {}", made.loop_ + 1);
    let mut said = match (made.split, copies) {
        (false, 0 | 1) => format!("{name} is on a new track."),
        (false, _) => format!("{name} is on a new track, {copies} copies."),
        (true, _) => {
            let tracks = if n == 1 {
                "a new track".to_owned()
            } else {
                format!("{n} new tracks")
            };
            let each = if copies > 1 {
                format!(", {copies} copies on each")
            } else {
                String::new()
            };
            format!("{name} is on {tracks}, one for each layer{each}.")
        }
    };
    if made.effects_not_copied {
        said.push_str(" Effects after the looper were not copied.");
    }
    for warning in &made.warnings {
        said.push(' ');
        said.push_str(warning);
    }
    said
}

type Args = Vec<(String, ArgValue)>;

/// `args` with the looper and the loop that they leave out.
fn complete(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &DocumentModel,
) -> Result<(PluginInstanceId, LoopId, Args), ControlError> {
    check_names(id, args)?;
    let all = doc.looper_slots();
    let named = args.iter().any(|(name, _)| name == "slot");
    let slot = if named {
        slot_in(args)
            .filter(|s| all.contains(s))
            .ok_or_else(|| ControlError::params(id, "`slot` names no looper"))?
    } else {
        let active = doc.loopers.active.resolve(&all);
        let why = if all.is_empty() {
            NO_LOOPER
        } else {
            CHOOSE_FIRST
        };
        active.ok_or_else(|| unavailable(why))?
    };
    let mut args = args.to_vec();
    if !named {
        args.insert(0, ("slot".into(), ArgValue::Int(slot.0 as i64)));
    }
    let loop_ = match args.iter().find(|(name, _)| name == "loop") {
        Some((_, ArgValue::Int(1))) => LoopId::One,
        Some((_, ArgValue::Int(2))) => LoopId::Two,
        Some(_) => return Err(ControlError::params(id, "`loop` must be 1 or 2")),
        None => {
            let last = doc.loopers.active.loop_of(slot);
            let spec = core_control::registry::find(id);
            if spec.is_some_and(|s| s.params.iter().any(|p| p.name == "loop")) {
                args.insert(1, ("loop".into(), ArgValue::Int(number(last).into())));
            }
            last
        }
    };
    Ok((slot, loop_, args))
}

fn perform(
    id: &str,
    args: &[(String, ArgValue)],
    host_time_ns: u64,
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let done = complete(id, args, doc);
    // The last value of a drag belongs to its step.
    if !(id == "looper.set_level" && done.is_ok()) {
        doc.end_looper_drag();
    }
    let (slot, loop_, args) = done?;
    let press = match id {
        "looper.loop_1" => Some(Press::Loop(LoopId::One)),
        "looper.loop_2" => Some(Press::Loop(LoopId::Two)),
        "looper.stop" => Some(Press::Stop),
        "looper.clear" => Some(Press::Clear(loop_)),
        "looper.clear_all" => Some(Press::ClearAll),
        _ => None,
    };
    if let Some(press) = press {
        let session = doc.session().clone();
        session
            .looper_press(slot.0, press, host_time_ns)
            .map_err(|e| from_viz(&e))?;
        return Ok(ran(doc));
    }
    if doc.editor.gesture_open() || doc.loopers.drag == Drag::Ending {
        return Err(unavailable(GESTURE_OPEN));
    }
    if id == "looper.to_track" {
        let split = |(name, v): &(String, ArgValue)| name == "split" && *v == ArgValue::Flag(true);
        let split = args.iter().any(split);
        let start = |s: &dyn DocSession| {
            let loop_ = number(loop_) - 1;
            s.looper_to_track(slot.0, loop_, split, host_time_ns)
        };
        let job = doc
            .try_start_job(JobKindRow::LoopToTrack, start)
            .map_err(|e| from_viz(&e))?;
        return Ok(Ran {
            job: Some(job),
            ..ran(doc)
        });
    }
    if id == "looper.next_output" {
        next_output(slot, loop_, doc)?;
        return Ok(ran(doc));
    }
    let result = change(id, &args, doc);
    doc.end_looper_drag();
    result.map_err(|e| from_viz(&e))?;
    Ok(ran(doc))
}

/// Sends the loop to the next output of its menu that it may go to, and
/// after the last one back to its channel; the status line names it.
fn next_output(
    slot: PluginInstanceId,
    loop_: LoopId,
    doc: &mut DocumentModel,
) -> Result<(), ControlError> {
    let (row, _) = (doc.session().looper(slot.0)).ok_or_else(|| unavailable(NO_LOOPER))?;
    let [one, two] = &row.loops;
    let now = if loop_ == LoopId::One { one } else { two }.output;
    let allowed: Vec<_> = row.outputs.iter().filter(|o| o.allowed).collect();
    let at = allowed.iter().position(|o| o.to == now);
    let next = allowed.get(at.map_or(0, |i| i + 1)).or(allowed.first());
    let next = next
        .filter(|o| o.to != now)
        .ok_or_else(|| unavailable(ON_MASTER))?;
    let mut args = vec![
        ("slot".to_owned(), ArgValue::Int(slot.0 as i64)),
        ("loop".to_owned(), ArgValue::Int(number(loop_).into())),
    ];
    args.extend(output_args(next.to));
    change("looper.set_output", &args, doc).map_err(|e| from_viz(&e))?;
    let said = format!("Loop {} → {}", number(loop_), next.title);
    doc.set_status(Some(said));
    Ok(())
}

/// Where a loop goes, for Co-Producer.
fn output_json(to: LoopOutputRow, row: &LooperRow) -> Value {
    let (name, bus) = output_name(to);
    let mut told = json!({ "to": name });
    if let Some(bus) = bus {
        let title = row.outputs.iter().find(|o| o.to == to);
        told["bus"] = json!(bus);
        told["name"] = json!(title.map(|o| &o.title));
    }
    told
}

fn change(id: &str, args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<(), VizError> {
    let result = doc.session().looper_change(id, args);
    doc.apply_result(result)
}

/// A value on a level's way: the step stays open for the next one. One
/// that met a busy core is left out, since another follows.
fn drag_to(command: &LooperCommand, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    let (slot, _, args) = complete(command.id, &command.args, doc)?;
    let busy = |e: &VizError| matches!(e, VizError::Busy { .. });
    match doc.loopers.drag {
        Drag::Open(_) => {}
        Drag::Ending => return Ok(ran(doc)),
        Drag::None if doc.editor.gesture_open() => return Err(unavailable(GESTURE_OPEN)),
        Drag::None => match doc.session().begin_edit(CHANGE) {
            Ok(()) => doc.loopers.drag = Drag::Open(slot),
            Err(e) if busy(&e) => return Ok(ran(doc)),
            Err(e) => return Err(from_viz(&e)),
        },
    }
    match change(command.id, &args, doc) {
        Err(e) if !busy(&e) => {
            doc.end_looper_drag();
            Err(from_viz(&e))
        }
        _ => Ok(ran(doc)),
    }
}

impl DocumentModel {
    /// Looper command `id` ran for a hand, on the looper used last: the loop
    /// it presses is the one that the next command without a loop is for.
    fn pressed_by_hand(&mut self, id: &str) {
        let loop_ = match id {
            "looper.loop_1" => LoopId::One,
            "looper.loop_2" => LoopId::Two,
            _ => return,
        };
        if let Some(slot) = self.active_looper() {
            self.loopers.active.press(slot, loop_);
        }
    }

    /// The song's loopers, in the mixer's order.
    pub fn loopers(&self) -> std::sync::Arc<[LooperPlace]> {
        let mut read = self.loopers.read.lock().unwrap_or_else(|e| e.into_inner());
        let version = self.snapshot().version;
        read_at(&mut read, (), version, || {
            let mut all = vec![];
            for strip in self.session().mixer()?.strips {
                let slots = strip.eq.iter().chain(&strip.inserts);
                for slot in slots.filter(|s| is_looper(s)) {
                    all.push(LooperPlace {
                        slot: slot.id,
                        strip: strip.name.clone(),
                    });
                }
            }
            Ok(all)
        })
        .rows
    }

    /// The song's loopers for Co-Producer: where each is, its options, and
    /// what its loops are and do.
    pub fn loopers_json(&self) -> Vec<Value> {
        let active = self.active_looper().map(|a| a.0);
        let told = self.loopers();
        let told = told.iter().filter_map(|place| {
            let (row, live) = self.session().looper(place.slot)?;
            let loops = [LoopId::One, LoopId::Two].map(|id| {
                // As its card has it: one the engine does not have, or not
                // yet, is not empty.
                let card = Loop::of(id, &row, &live);
                let l = card.row;
                let state = if card.loading {
                    "loading"
                } else {
                    state_name(card.state)
                };
                let mut told = json!({
                    "loop": number(id),
                    "state": state,
                    "layers": l.shown,
                    "undone_layers": l.layers.saturating_sub(l.shown),
                    "length": {
                        "unit": unit_name(l.unit),
                        "count": l.count,
                        "recorded_beats": l.beats,
                    },
                    "level_db": format!("{:.1}", l.level_db),
                    "output": output_json(l.output, &row),
                    "reverse": l.reverse,
                    "half": l.half,
                });
                if l.missing {
                    told["files_missing"] = json!(true);
                }
                if let Some(why) = &l.file_error {
                    told["file_error"] = json!(why);
                }
                told
            });
            Some(json!({
                "slot": place.slot,
                "strip": place.strip,
                "active": active == Some(place.slot),
                "take_turns": row.take_turns,
                "stop_at": stop_name(row.stop_at),
                "with_song": row.with_song,
                "loops": loops,
            }))
        });
        told.collect()
    }

    /// What Co-Producer is told after it ran looper command `id`, when that
    /// is not done yet: a press waits for its beat, a clear leaves the song
    /// once every layer it clears is there, and tracks need their files.
    pub fn looper_asked(&self, id: &str, args: &[(String, ArgValue)]) -> Option<&'static str> {
        let cleared = match id {
            "looper.loop_1" | "looper.loop_2" | "looper.stop" => {
                return Some("pressed; it acts when its beat or its Stop At comes");
            }
            "looper.clear" => {
                let (_, loop_, _) = complete(id, args, self).ok()?;
                vec![usize::from(number(loop_)) - 1]
            }
            "looper.clear_all" => vec![0, 1],
            "looper.to_track" => {
                return Some("started; the tracks come when their files are made");
            }
            _ => return None,
        };
        let (row, _) = self.session().looper(slot_in(args)?.0)?;
        let left = |i: &usize| row.loops.get(*i).is_some_and(|l| l.layers > 0);
        let waits = cleared.iter().any(left);
        waits.then_some("asked for; it is silent now and leaves the song shortly")
    }

    fn looper_slots(&self) -> Vec<PluginInstanceId> {
        let all = self.loopers();
        all.iter().map(|l| PluginInstanceId(l.slot)).collect()
    }

    /// Whether the song has a looper.
    pub fn has_looper(&self) -> bool {
        !self.loopers().is_empty()
    }

    fn active_looper(&self) -> Option<PluginInstanceId> {
        self.loopers.active.resolve(&self.looper_slots())
    }

    /// The loop that a key acts on, if looper `slot` is the active one.
    pub fn armed_loop(&self, slot: u64) -> Option<LoopId> {
        let active = self.active_looper().filter(|a| a.0 == slot)?;
        Some(self.loopers.active.loop_of(active))
    }

    /// Whether a dragged level holds the edit open.
    pub(crate) fn looper_drag_open(&self) -> bool {
        self.loopers.drag != Drag::None
    }

    /// Closes a dragged level's undo step, if one is open: its last value
    /// came, or the panel went away under it.
    pub fn end_looper_drag(&mut self) {
        if !self.looper_drag_open() {
            return;
        }
        let result = self.session().end_edit();
        self.loopers.drag = match &result {
            Err(VizError::Busy { .. }) => Drag::Ending,
            _ => Drag::None,
        };
        match self.apply_result(result) {
            Ok(()) | Err(VizError::Busy { .. }) => {}
            Err(e) => self.report(&e),
        }
    }

    /// [`DocumentModel::end_looper_drag`] if the level is looper `slot`'s:
    /// its window closes.
    pub(crate) fn end_looper_drag_of(&mut self, slot: u64) {
        if self.loopers.drag == Drag::Open(PluginInstanceId(slot)) {
            self.end_looper_drag();
        }
    }

    /// Tries again to close a dragged level's step.
    pub(crate) fn retry_looper_drag(&mut self) {
        if self.loopers.drag == Drag::Ending {
            self.end_looper_drag();
        }
    }
}
