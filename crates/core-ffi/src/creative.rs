//! Co-Producer's creative commands and reads (plan 8e Task 3; Rulings
//! 1–4): the core-model commands `automation.write` builds
//! ([`commands_for`]), the target's own units to the stored 0–1
//! ([`to_stored`]) and back, and the reads of a track's notes and of a
//! target's automation. The preview (`co_producer::preview_items`) and
//! the apply (`Session::run_creative`) both build through
//! [`commands_for`], so what the composer says yes to is what runs. Every
//! argument is hostile: each is read by name and checked again here.
//!
//! No command here writes notes (owner, 2026-11-16): notes are only read.

use crate::automation::parse_automation_target;
use crate::error::VizError;
use crate::events::{automation_target_of, automation_target_row};
use crate::mixer_chores::PluginLookup;
use crate::tracks::{TrackKindRow, track_kind};
use core_control::registry::{self, ArgValue, CREATIVE_IDS};
use core_model::automation::{
    AutomationTarget, fader_db, fader_norm, pan_norm, pan_of, strip_of, switch_on, target_exists,
};
use core_model::command::{AutomationWrite, Command, EventCmd};
use core_model::diff::{bar_of, shown_name};
use core_model::document::Document;
use core_model::event::{Event, EventBody, PerNoteKind};
use core_model::ids::{LaneId, SeqId};
use core_model::mixer::{GAIN_FLOOR_DB, GAIN_MAX_DB};
use core_model::query::routing::resolve;
use core_model::shape::{DEFAULT_BEND, SegmentShape};
use core_model::thin::Thinning;
use core_model::time::Tick;

/// The most notes or points one read gives (plan 8e Rulings 3 and 7).
pub const MAX_READ: usize = 4096;

/// The longest name a new automation track gets (plan 8e Ruling 2).
const MAX_LANE_NAME: usize = 64;

/// One note of a read, in ticks at 15 360 per quarter note.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoteRow {
    /// Its start tick.
    pub start: u64,
    /// Note number 0–127.
    pub pitch: u8,
    /// Its length in ticks.
    pub length: u64,
    /// Its attack velocity, 7-bit.
    pub velocity: u8,
    /// The MIDI channel it plays on, 1–16, as `midi.set_notes` takes it
    /// (gap slice Task 19): its own, else its destination's, else 1.
    pub channel: u8,
    /// It is muted.
    pub mute: bool,
    /// Its per-note values, by offset.
    pub per_note: Vec<PerNoteRow>,
}

/// One per-note value of a note (gap slice Task 19).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PerNoteRow {
    /// Ticks from the note's start.
    pub offset: u64,
    /// `registered`, `assignable` or `bend`.
    pub kind: String,
    /// The controller's number (registered and assignable).
    pub number: Option<u8>,
    /// The 32-bit value.
    pub value: u32,
}

/// One controller point of a read (gap slice Task 19), in
/// `midi.write_controller`'s words and ranges: `kind` cc, bend, pressure
/// or program; `number` for cc only; `value` 0–127 (bend −8192 to 8191,
/// 0 the centre).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ControllerRow {
    /// Its tick.
    pub tick: u64,
    /// `cc`, `bend`, `pressure` or `program`.
    pub kind: String,
    /// The CC's number; None for the other kinds.
    pub number: Option<u8>,
    /// Its value in the write's range.
    pub value: i32,
    /// The MIDI channel it plays on, 1–16.
    pub channel: u8,
}

/// A pattern on a track, which plays hits and holds no notes (step
/// sequencer plan Task 7).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PatternPlaceRow {
    /// Its region, for `pattern.get`.
    pub region: u64,
    /// The region's name, safe to show.
    pub name: String,
    /// Its first tick.
    pub tick: u64,
    /// Its length in ticks.
    pub length: u64,
    /// The hits of one pass, muted ones included.
    pub hits: u64,
}

/// A track's notes for Co-Producer (plan 8e Ruling 3).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CoProducerNotesRow {
    /// The sequence.
    pub seq: u64,
    /// The track.
    pub lane: u64,
    /// The track's name, safe to show.
    pub name: String,
    /// The active take's notes, by start then pitch.
    pub notes: Vec<NoteRow>,
    /// Its controller points of the kinds asked for, by tick then kind
    /// (gap slice Task 19). Notes, their per-note values and controllers
    /// together are at most [`MAX_READ`], the notes first.
    pub controllers: Vec<ControllerRow>,
    /// The patterns on the take whose region, or a repeat of its loop,
    /// reaches into the range, by start.
    pub patterns: Vec<PatternPlaceRow>,
    /// More was in range than listed.
    pub truncated: bool,
}

/// One automation point of a read, in the target's own units.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CurvePointRow {
    /// Its tick.
    pub tick: u64,
    /// Its value in the target's units.
    pub value: f64,
    /// The curve after it: straight, hold, ease_in, ease_out or s_curve,
    /// with `:<bend>` when the bend is not 500 (the shape of an
    /// `automation.write` or `automation.set_shape`).
    pub shape: String,
}

/// A target's automation for Co-Producer (plan 8e Ruling 7).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CoProducerCurveRow {
    /// The target as given.
    pub target: String,
    /// "<strip name> <fader|pan|mute|solo|send n|param name>", safe to
    /// show.
    pub target_name: String,
    /// "dB", "%", "on/off", or "" for a parameter.
    pub unit: String,
    /// The lowest value in the unit.
    pub min: f64,
    /// The highest value in the unit.
    pub max: f64,
    /// The bar of `start`, from 1.
    pub start_bar: u32,
    /// The bar of `end`, from 1.
    pub end_bar: u32,
    /// The points in `start..=end`, by tick, at most [`MAX_READ`].
    pub points: Vec<CurvePointRow>,
    /// More points were in range than listed.
    pub truncated: bool,
}

fn bad(message: impl Into<String>) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

/// The target's units (Ruling 1).
enum Scale {
    /// A fader or send level, dB −144..=12.
    Level,
    /// Pan, percent −100..=100.
    Pan,
    /// Mute or solo, 0 or 1.
    Switch,
    /// A plug-in parameter in its own range.
    Param {
        name: String,
        min: f64,
        max: f64,
        stepped: bool,
        /// Its taper (spec §10): a log parameter's stored 0–1 is
        /// geometric.
        taper: core_model::automation::ParamTaper,
    },
}

impl Scale {
    /// A plug-in parameter's range and taper.
    fn param_scale(
        min: f64,
        max: f64,
        stepped: bool,
        taper: core_model::automation::ParamTaper,
    ) -> core_model::automation::ParamScale {
        core_model::automation::ParamScale {
            min,
            max,
            stepped,
            taper,
        }
    }
}

/// The text `t` is spelled with (`fader:<strip>` and so on).
fn target_text(t: AutomationTarget) -> String {
    crate::automation::automation_target_text(automation_target_row(t))
}

fn no_target(text: &str) -> VizError {
    let shown: String = text.chars().take(64).collect();
    bad(format!("This song has no {}.", shown_name(&shown)))
}

/// `text` as a target of this song: "This song has no <target>."
/// otherwise.
fn target_of(doc: &Document, text: &str) -> Result<AutomationTarget, VizError> {
    let t = parse_automation_target(text.to_string())
        .map(automation_target_of)
        .ok_or_else(|| no_target(text))?;
    if !target_exists(doc, t) || matches!(t, AutomationTarget::VelocityScale(_)) {
        return Err(no_target(text));
    }
    Ok(t)
}

/// `seq`, a top-level sequence of `doc`: "This song has no sequence
/// <seq>." otherwise.
fn top_seq(doc: &Document, seq: u64) -> Result<SeqId, VizError> {
    let id = SeqId(seq);
    let top = doc.sequence(id).is_ok()
        && core_model::query::use_counts(doc)
            .get(&id)
            .is_some_and(|n| *n == 0);
    if top {
        Ok(id)
    } else {
        Err(bad(format!("This song has no sequence {seq}.")))
    }
}

/// The units of `t`, which exists in `doc`; a parameter needs its
/// plug-in running (plan 8d's sentence otherwise).
fn scale_of(
    doc: &Document,
    t: AutomationTarget,
    host: &dyn PluginLookup,
) -> Result<Scale, VizError> {
    Ok(match t {
        AutomationTarget::StripFader(_)
        | AutomationTarget::SendLevel(..)
        | AutomationTarget::VcaFader(_) => Scale::Level,
        AutomationTarget::StripPan(_) => Scale::Pan,
        AutomationTarget::StripMute(_) | AutomationTarget::StripSolo(_) => Scale::Switch,
        AutomationTarget::PluginParam(slot, param) => {
            let rows = host.params(slot).ok_or_else(|| {
                bad(format!(
                    "The plug-in in slot {} is not running yet; read plugin_params again in a moment.",
                    slot.0
                ))
            })?;
            let row = rows
                .into_iter()
                .find(|r| r.id == param.0 && !r.hidden)
                .ok_or_else(|| {
                    bad(format!("Slot {} has no parameter {}.", slot.0, param.0))
                })?;
            Scale::Param {
                name: shown_name(&row.name),
                min: row.min,
                max: row.max,
                stepped: row.stepped,
                taper: row.taper.into(),
            }
        }
        // The creative grammar (`registry::automation_target`) does not
        // spell it; this keeps `to_stored` safe alone.
        AutomationTarget::VelocityScale(_) => {
            return Err(no_target(&target_text(t)));
        }
    })
    .and_then(|s| {
        // `t` was checked by the caller; this keeps `to_stored` safe alone.
        if target_exists(doc, t) {
            Ok(s)
        } else {
            Err(no_target(&target_text(t)))
        }
    })
}

/// A whole value as text: at most 6 decimals, trailing zeros dropped.
fn shown_value(v: f64) -> String {
    let t = format!("{v:.6}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.into() }
}

/// What `t` is called after its strip's name: `fader`, `pan`, `mute`,
/// `solo`, `send <n>` or the parameter's name.
fn kind_name(t: AutomationTarget, scale: &Scale) -> String {
    match (t, scale) {
        (_, Scale::Param { name, .. }) => name.clone(),
        (AutomationTarget::StripFader(_) | AutomationTarget::VcaFader(_), _) => "fader".into(),
        (AutomationTarget::StripPan(_), _) => "pan".into(),
        (AutomationTarget::StripMute(_), _) => "mute".into(),
        (AutomationTarget::StripSolo(_), _) => "solo".into(),
        (AutomationTarget::SendLevel(_, i), _) => format!("send {}", u32::from(i.0) + 1),
        _ => "automation".into(),
    }
}

/// What `t` belongs to: its strip's name, or its VCA's label ("VCA Kit").
fn owner_name(doc: &Document, t: AutomationTarget) -> String {
    if let AutomationTarget::VcaFader(v) = t {
        return doc
            .mixer()
            .vca(v)
            .map(|x| core_model::groups::vca_label(&x.name))
            .unwrap_or_default();
    }
    strip_of(doc, t)
        .and_then(|s| doc.mixer().strip(s).ok())
        .map(|s| s.name.clone())
        .unwrap_or_default()
}

/// "<strip name> <kind>", safe to show.
fn target_name(doc: &Document, t: AutomationTarget, scale: &Scale) -> String {
    let owner = owner_name(doc, t);
    shown_name(format!("{owner} {}", kind_name(t, scale)).trim())
}

/// Ruling 2's name of a new automation track: "<strip name> <kind>
/// Automation", cut to 64 characters.
fn lane_name(doc: &Document, t: AutomationTarget, scale: &Scale) -> String {
    let owner = owner_name(doc, t);
    let full = format!("{owner} {} Automation", kind_name(t, scale));
    let cut: String = full.trim().chars().take(MAX_LANE_NAME).collect();
    match cut.trim_end() {
        "" => "Automation".into(),
        c => c.into(),
    }
}

fn convert(t: AutomationTarget, scale: &Scale, value: f64) -> Result<f64, VizError> {
    let label = match t {
        AutomationTarget::StripFader(_) | AutomationTarget::VcaFader(_) => "fader",
        AutomationTarget::SendLevel(..) => "send",
        AutomationTarget::StripPan(_) => "pan",
        AutomationTarget::StripMute(_) => "mute",
        _ => "solo",
    };
    match scale {
        Scale::Level => {
            if !(GAIN_FLOOR_DB..=GAIN_MAX_DB).contains(&value) {
                return Err(bad(format!("{label} is \u{2212}144 to 12.")));
            }
            Ok(fader_norm(value))
        }
        Scale::Pan => {
            if !(-100.0..=100.0).contains(&value) {
                return Err(bad(format!("{label} is \u{2212}100 to 100.")));
            }
            Ok(pan_norm(value / 100.0))
        }
        Scale::Switch => {
            if value != 0.0 && value != 1.0 {
                return Err(bad(format!("{label} is 0 to 1.")));
            }
            Ok(value)
        }
        Scale::Param {
            name,
            min,
            max,
            stepped,
            taper,
        } => {
            if !(min.is_finite() && max.is_finite() && (*min..=*max).contains(&value)) {
                return Err(bad(format!(
                    "{name} is {} to {}.",
                    shown_value(*min),
                    shown_value(*max)
                )));
            }
            if *stepped && value.fract() != 0.0 {
                return Err(bad(format!("{name} takes whole values.")));
            }
            if max > min {
                Ok(Scale::param_scale(*min, *max, *stepped, *taper).normalised(value))
            } else {
                Ok(0.0)
            }
        }
    }
}

/// A value in the target's units to the stored 0–1, or Ruling 1's refusal.
pub fn to_stored(
    doc: &Document,
    target: AutomationTarget,
    value: f64,
    host: &dyn PluginLookup,
) -> Result<f64, VizError> {
    let scale = scale_of(doc, target, host)?;
    convert(target, &scale, value)
}

/// A stored 0–1 in the target's units.
fn from_stored(scale: &Scale, v: f64) -> f64 {
    match scale {
        Scale::Level => fader_db(v),
        Scale::Pan => pan_of(v) * 100.0,
        Scale::Switch => {
            if switch_on(v) {
                1.0
            } else {
                0.0
            }
        }
        Scale::Param {
            min,
            max,
            stepped,
            taper,
            ..
        } => Scale::param_scale(*min, *max, *stepped, *taper).plain(v),
    }
}

fn arg<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a ArgValue> {
    args.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

fn need_int(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<u64, VizError> {
    match arg(args, name) {
        Some(ArgValue::Int(i)) => {
            u64::try_from(*i).map_err(|_| bad(format!("{id}: `{name}` is out of range")))
        }
        Some(_) => Err(bad(format!("{id}: `{name}` must be a whole number"))),
        None => Err(bad(format!("{id}: give `{name}`"))),
    }
}

fn need_text<'a>(
    id: &str,
    args: &'a [(String, ArgValue)],
    name: &str,
) -> Result<&'a str, VizError> {
    match arg(args, name) {
        Some(ArgValue::Text(t)) => Ok(t),
        _ => Err(bad(format!("{id}: give `{name}` as text"))),
    }
}

/// A tick of a command or read: at most `i64::MAX`.
fn tick(id: &str, name: &str, v: u64) -> Result<Tick, VizError> {
    i64::try_from(v)
        .map(Tick)
        .map_err(|_| bad(format!("{id}: `{name}` is out of range")))
}

/// The shape a `shape` argument of `automation.write`, `automation.set_shape`
/// or `transport.insert_tempo` names (bend 500).
pub(crate) fn shape_named(name: &str) -> Option<SegmentShape> {
    let bend = DEFAULT_BEND;
    Some(match name {
        "straight" => SegmentShape::Straight,
        "hold" => SegmentShape::Hold,
        "ease_in" => SegmentShape::EaseIn { bend },
        "ease_out" => SegmentShape::EaseOut { bend },
        "s_curve" => SegmentShape::SCurve { bend },
        _ => return None,
    })
}

/// The name of `shape` as a `shape` argument spells it, with `:<bend>` added
/// when the bend is not the default 500.
pub fn shape_name(shape: SegmentShape) -> String {
    let (name, bend) = match shape {
        SegmentShape::Straight => return "straight".into(),
        SegmentShape::Hold => return "hold".into(),
        SegmentShape::EaseIn { bend } => ("ease_in", bend),
        SegmentShape::EaseOut { bend } => ("ease_out", bend),
        SegmentShape::SCurve { bend } => ("s_curve", bend),
    };
    if bend == DEFAULT_BEND {
        name.into()
    } else {
        format!("{name}:{bend}")
    }
}

/// The shape a required `shape` argument names.
fn shape_arg(id: &str, args: &[(String, ArgValue)]) -> Result<SegmentShape, VizError> {
    match arg(args, "shape") {
        Some(ArgValue::Text(t)) => {
            shape_named(t).ok_or_else(|| bad(format!("{id}: {}", registry::SHAPE_REFUSED)))
        }
        _ => Err(bad(format!("{id}: {}", registry::SHAPE_REFUSED))),
    }
}

/// `automation.set_shape`'s refusal when no segment of the target starts
/// in the range.
pub const NO_SEGMENT: &str = "no segment of that target starts in the range";

/// `automation.set_shape`: one `SetShape` over the active-take points of
/// `target` in `start..end` of sequence `seq`. A point's shape governs the
/// segment after it, so a point exactly at `end` is left alone: it starts
/// the segment after the range.
fn set_shape_commands(
    doc: &Document,
    seq: SeqId,
    target: AutomationTarget,
    range: (Tick, Tick),
    shape: SegmentShape,
) -> Result<Vec<Command>, VizError> {
    if !target.is_curvable() {
        return Err(bad("this value can't be curved"));
    }
    let mut events = Vec::new();
    for lane in &doc.sequence(seq)?.lanes {
        let Some(take) = lane.active() else { continue };
        for e in take.events.values() {
            if let EventBody::Automation { target: et, .. } = e.body
                && et == target
                && e.tick >= range.0
                && e.tick < range.1
            {
                events.push((e.tick, e.id));
            }
        }
    }
    if events.is_empty() {
        return Err(bad(NO_SEGMENT));
    }
    events.sort();
    Ok(vec![Command::Event(EventCmd::SetShape {
        events: events.into_iter().map(|(_, e)| e).collect(),
        shape,
    })])
}

/// The thinning an `amount` argument of `automation.thin` names.
fn amount_arg(id: &str, args: &[(String, ArgValue)]) -> Result<Thinning, VizError> {
    match arg(args, "amount") {
        None => Ok(Thinning::Medium),
        Some(ArgValue::Text(t)) if t == "low" => Ok(Thinning::Low),
        Some(ArgValue::Text(t)) if t == "medium" => Ok(Thinning::Medium),
        Some(ArgValue::Text(t)) if t == "high" => Ok(Thinning::High),
        _ => Err(bad(format!("{id}: {}", registry::AMOUNT_REFUSED))),
    }
}

/// `automation.thin`: one `ThinAutomation` over the active-take points of
/// `target` in `start..=end` of sequence `seq`.
fn thin_commands(
    doc: &Document,
    seq: SeqId,
    target: AutomationTarget,
    range: (Tick, Tick),
    thinning: Thinning,
    stepped: bool,
) -> Result<Vec<Command>, VizError> {
    let mut events = Vec::new();
    for lane in &doc.sequence(seq)?.lanes {
        let Some(take) = lane.active() else { continue };
        events.extend(take.events.values().filter_map(|e| match e.body {
            EventBody::Automation { target: et, .. }
                if et == target && e.tick >= range.0 && e.tick <= range.1 =>
            {
                Some(e.id)
            }
            _ => None,
        }));
    }
    if events.is_empty() {
        return Err(bad(core_model::thin::NOTHING_TO_THIN));
    }
    Ok(vec![Command::Event(EventCmd::ThinAutomation {
        events,
        thinning,
        stepped: stepped.then_some(target).into_iter().collect(),
    })])
}

/// The core-model commands for `automation.write`,
/// `automation.set_shape` and `automation.thin` (CREATIVE_IDS), in
/// order; Ruling 1's refusals, all found from `doc` (and `host`) before
/// any command is built. `args` are the registry's, read by name and
/// checked again.
pub fn commands_for(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    if !CREATIVE_IDS.contains(&id) {
        let shown: String = id.chars().take(64).collect();
        return Err(bad(format!(
            "{} is not a creative command.",
            shown_name(&shown)
        )));
    }
    let seq = top_seq(doc, need_int(id, args, "seq")?)?;
    let target = target_of(doc, need_text(id, args, "target")?)?;
    let (start, end) = (need_int(id, args, "start")?, need_int(id, args, "end")?);
    if end <= start {
        return Err(bad(format!("{id}: `end` must be after `start`")));
    }
    let (start_tick, end_tick) = (tick(id, "start", start)?, tick(id, "end", end)?);
    if id == "automation.set_shape" {
        let shape = shape_arg(id, args)?;
        return set_shape_commands(doc, seq, target, (start_tick, end_tick), shape);
    }
    if id == "automation.thin" {
        let thinning = amount_arg(id, args)?;
        // A parameter that holds its values must not be thinned as a ramp:
        // only its running plug-in says which it is.
        let stepped = matches!(
            scale_of(doc, target, host)?,
            Scale::Switch | Scale::Param { stepped: true, .. }
        );
        let range = (start_tick, end_tick);
        return thin_commands(doc, seq, target, range, thinning, stepped);
    }
    let list = registry::point_list(need_text(id, args, "points")?, start, end).map_err(bad)?;
    let scale = scale_of(doc, target, host)?;
    let mut points = Vec::with_capacity(list.len());
    for (t, v) in list {
        points.push((tick(id, "points", t)?, convert(target, &scale, v)?));
    }
    let shape = match arg(args, "shape") {
        None => SegmentShape::Straight,
        Some(ArgValue::Text(t)) => {
            shape_named(t).ok_or_else(|| bad(format!("{id}: {}", registry::SHAPE_REFUSED)))?
        }
        Some(_) => return Err(bad(format!("{id}: {}", registry::SHAPE_REFUSED))),
    };
    Ok(vec![Command::WriteAutomation(AutomationWrite {
        seq,
        target,
        start: start_tick,
        end: end_tick,
        points,
        shape,
        end_shape: SegmentShape::Straight,
        lane_name: lane_name(doc, target, &scale),
    })])
}

/// Ruling 3's read: the notes of track `lane` of sequence `seq`'s active
/// take, those starting in `[start, end)` when a range is given, by start
/// then pitch, and (gap slice Task 19) the controller points of `kinds`
/// (words of `core_control::request::MIDI_READ_KINDS`, each once; empty:
/// the notes alone). Notes with their per-note values, then controllers,
/// at most [`MAX_READ`] in all. Changes nothing.
pub fn notes_of(
    doc: &Document,
    seq: u64,
    lane: u64,
    start: Option<u64>,
    end: Option<u64>,
    kinds: &[String],
) -> Result<CoProducerNotesRow, VizError> {
    let id = "co_producer.midi_notes";
    let s = top_seq(doc, seq)?;
    let range = match (start, end) {
        (None, None) => None,
        (Some(a), Some(b)) if b > a => Some((tick(id, "start", a)?, tick(id, "end", b)?)),
        (Some(_), Some(_)) => return Err(bad(format!("{id}: `end` must be after `start`"))),
        _ => {
            return Err(bad(format!(
                "{id}: give both `start` and `end`, or neither"
            )));
        }
    };
    let kinds: Vec<&str> = if kinds.is_empty() {
        vec!["notes"]
    } else {
        let joined = kinds.join(",");
        if joined.len() > registry::LIST_TEXT_MAX {
            return Err(bad(format!("{id}: `kinds` is too long")));
        }
        let words = core_control::request::midi_kinds(&joined)
            .map_err(|m| bad(format!("{id}: `kinds` {m}")))?;
        core_control::request::MIDI_READ_KINDS
            .iter()
            .copied()
            .filter(|k| words.iter().any(|w| w == k))
            .collect()
    };
    let l = doc
        .sequence(s)?
        .lane(LaneId(lane))
        .ok_or_else(|| bad(format!("Track {lane} is not in sequence {seq}.")))?;
    if track_kind(doc, s, l.id)? == TrackKindRow::Audio {
        return Err(bad(format!(
            "Track {} is not a MIDI or instrument track.",
            shown_name(&l.name)
        )));
    }
    let channel_of = |e: &Event| {
        resolve(doc, l, e)
            .group_channel
            .map_or(1, |(_, c)| c.min(15) + 1)
    };
    // A take's events are in time order.
    let events: Vec<&Event> = l
        .active()
        .map(|take| {
            take.events
                .values()
                .filter(|e| range.is_none_or(|(a, b)| e.tick >= a && e.tick < b))
                .collect()
        })
        .unwrap_or_default();
    let held = l.active().into_iter().flat_map(|take| take.events.values());
    let patterns = held
        .filter_map(|e| {
            let (Some(p), EventBody::MidiRegion { length, .. }) = (e.pattern(), &e.body) else {
                return None;
            };
            let reaches = |(a, b)| {
                let passes = crate::translate::pattern::passes(doc, e, *length);
                passes.iter().any(|(from, to)| *from < b && *to > a)
            };
            range.is_none_or(reaches).then(|| PatternPlaceRow {
                region: e.id.0,
                name: core_model::diff::region_name(doc, e),
                tick: u64::try_from(e.tick.0).unwrap_or(0),
                length: u64::try_from(length.0).unwrap_or(0),
                hits: p.hit_count(*length),
            })
        })
        .collect();
    let mut notes: Vec<NoteRow> = Vec::new();
    let mut controllers: Vec<ControllerRow> = Vec::new();
    for e in events {
        let Ok(at) = u64::try_from(e.tick.0) else {
            continue;
        };
        match &e.body {
            EventBody::Note {
                pitch,
                velocity,
                duration,
                per_note,
                ..
            } if kinds.contains(&"notes") => {
                let mut points: Vec<PerNoteRow> = per_note
                    .iter()
                    .map(|p| {
                        let (kind, number) = match p.kind {
                            PerNoteKind::Registered(n) => ("registered", Some(n)),
                            PerNoteKind::Assignable(n) => ("assignable", Some(n)),
                            PerNoteKind::PitchBend => ("bend", None),
                        };
                        PerNoteRow {
                            offset: u64::try_from(p.offset.0).unwrap_or(0),
                            kind: kind.into(),
                            number,
                            value: p.value,
                        }
                    })
                    .collect();
                points.sort_by(|a, b| {
                    (a.offset, &a.kind, a.number).cmp(&(b.offset, &b.kind, b.number))
                });
                notes.push(NoteRow {
                    start: at,
                    pitch: *pitch,
                    length: u64::try_from(duration.0).unwrap_or(0),
                    // The inverse of `input::upscale_velocity`.
                    velocity: u8::try_from(velocity >> 9).unwrap_or(127),
                    channel: channel_of(e),
                    mute: e.mute,
                    per_note: points,
                });
            }
            body => {
                // The inverse of `passes::up32` at 7 and 14 bits.
                let seven = |v: u32| (v >> 25) as i32;
                let point = match body {
                    EventBody::Cc { index, value } => Some(("cc", Some(*index), seven(*value))),
                    EventBody::PitchBend { value } => {
                        Some(("bend", None, (value >> 18) as i32 - 8192))
                    }
                    EventBody::ChannelPressure { value } => Some(("pressure", None, seven(*value))),
                    EventBody::Program { program, .. } => {
                        Some(("program", None, i32::from(*program)))
                    }
                    _ => None,
                };
                if let Some((kind, number, value)) = point
                    && kinds.contains(&kind)
                {
                    controllers.push(ControllerRow {
                        tick: at,
                        kind: kind.into(),
                        number,
                        value,
                        channel: channel_of(e),
                    });
                }
            }
        }
    }
    notes.sort_by_key(|n| (n.start, n.pitch));
    let rank = |k: &str| {
        core_control::request::MIDI_READ_KINDS
            .iter()
            .position(|w| *w == k)
            .unwrap_or(usize::MAX)
    };
    controllers.sort_by_key(|a| (a.tick, rank(&a.kind), a.number, a.channel));
    // Notes first, each with its per-note values, then controllers.
    let mut room = MAX_READ;
    let mut kept = 0;
    for n in &notes {
        let cost = 1 + n.per_note.len();
        if cost > room {
            break;
        }
        room -= cost;
        kept += 1;
    }
    let mut truncated = kept < notes.len();
    notes.truncate(kept);
    if truncated {
        controllers.clear();
    } else if controllers.len() > room {
        truncated = true;
        controllers.truncate(room);
    }
    Ok(CoProducerNotesRow {
        seq,
        lane,
        name: shown_name(&l.name),
        notes,
        controllers,
        patterns,
        truncated,
    })
}

/// Ruling 7's read: `target`'s automation points in sequence `seq` (the
/// active take of every track), in `start..=end`, by tick, in the
/// target's units, at most [`MAX_READ`]. Changes nothing.
pub fn curve_of(
    doc: &Document,
    seq: u64,
    target: &str,
    start: u64,
    end: u64,
    host: &dyn PluginLookup,
) -> Result<CoProducerCurveRow, VizError> {
    let id = "co_producer.automation";
    let s = top_seq(doc, seq)?;
    let t = target_of(doc, target)?;
    if end <= start {
        return Err(bad(format!("{id}: `end` must be after `start`")));
    }
    let (a, b) = (tick(id, "start", start)?, tick(id, "end", end)?);
    let scale = scale_of(doc, t, host)?;
    let mut points: Vec<CurvePointRow> = Vec::new();
    for lane in &doc.sequence(s)?.lanes {
        let Some(take) = lane.active() else { continue };
        for e in take.events.values() {
            if let EventBody::Automation {
                target: et,
                value,
                shape,
            } = e.body
                && et == t
                && e.tick >= a
                && e.tick <= b
                && let Ok(tick) = u64::try_from(e.tick.0)
            {
                points.push(CurvePointRow {
                    tick,
                    value: from_stored(&scale, value),
                    shape: shape_name(shape),
                });
            }
        }
    }
    points.sort_by_key(|p| p.tick);
    let truncated = points.len() > MAX_READ;
    points.truncate(MAX_READ);
    let (unit, min, max) = match &scale {
        Scale::Level => ("dB", GAIN_FLOOR_DB, GAIN_MAX_DB),
        Scale::Pan => ("%", -100.0, 100.0),
        Scale::Switch => ("on/off", 0.0, 1.0),
        Scale::Param { min, max, .. } => ("", *min, *max),
    };
    Ok(CoProducerCurveRow {
        target: target_text(t),
        target_name: target_name(doc, t, &scale),
        unit: unit.into(),
        min,
        max,
        start_bar: bar_of(doc, s, a),
        end_bar: bar_of(doc, s, b),
        points,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `core-control`'s grammar check and the app's parser agree.
    #[test]
    fn the_two_target_grammars_agree() {
        let long = format!("fader:{}", "1".repeat(70));
        let cases = [
            "fader:1",
            "pan:0",
            "mute:22",
            "solo:3",
            "send:1:1",
            "send:1:0",
            "send:1:65536",
            "send:1:65537",
            "param:4:0",
            "param:4",
            "fader:1:2",
            "fader:",
            "fader:-1",
            "fader:+1",
            "fader: 1",
            "Fader:1",
            "velocity:1",
            "",
            ":",
            "fader:18446744073709551615",
            "fader:18446744073709551616",
            "pan:1\0",
            "vca:1",
            "vca:",
            "vca:x",
            "vca:1:2",
            "VCA:1",
            long.as_str(),
        ];
        for c in cases {
            assert_eq!(
                parse_automation_target(c.to_string()).is_some(),
                registry::automation_target(c).is_ok(),
                "{c:?}"
            );
        }
    }
}
