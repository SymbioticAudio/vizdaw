//! Co-Producer's note chores and markers (plan 8c Task 2; Rulings 2 and
//! 4), Insert Tempo and Meter Change (slice s88 Task 10b), and the tempo,
//! meter and marker edits (gap slice Task 11): the
//! core-model command each of [`CHORE_IDS`] builds from its
//! registry arguments. The preview (`co_producer::preview_items`) and the
//! apply (`Session::run_chore`) both build through [`command_for`], so
//! what the composer says yes to is what runs. Every argument is hostile:
//! each is read by name and checked again here.
//!
//! Also the one-call export's plan (plan 8c Task 3; Ruling 1,
//! [`export_plan`]): the menu's own command into a new dated folder.

use crate::control::{ControlArg, ControlValue};
use crate::error::VizError;
use core_control::co_producer::{Output, check_output, id_list, output};
use core_control::registry::{ArgValue, GRIDS};
use core_control::request::ExportWhat;
use core_model::command::{Command, SequenceCmd};
use core_model::document::Document;
use core_model::ids::{LaneId, SeqId, StripId};
use core_model::meter::{Meter, MeterEntry, MeterMap};
use core_model::modify::{
    Amount, ChangeOp, DurationOp, Modify, Quantize, Transpose, ValueOp, ValueTarget,
};
use core_model::sequence::Marker;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::Tick;
use std::path::Path;

/// The seventeen chores: seven note chores (gap slice Task 9 adds four), the marker commands, then Insert
/// Tempo Change and Insert Meter Change (slice s88 Task 10b), then the
/// tempo, meter and marker edits (gap slice Task 11).
pub const CHORE_IDS: &[&str] = &[
    "modify.quantize_notes",
    "modify.transpose_notes",
    "modify.velocity_notes",
    "modify.move_notes",
    "modify.length_notes",
    "modify.humanize_notes",
    "modify.thin_notes",
    "marker.add",
    "marker.rename",
    "marker.remove",
    "transport.insert_tempo",
    "transport.insert_meter",
    "transport.set_tempo",
    "transport.set_meter",
    "transport.remove_tempo",
    "transport.remove_meter",
    "marker.move",
];

/// The chores a preview can list (all but `marker.add`, which only adds).
pub const PREVIEWABLE_CHORES: &[&str] = &[
    "modify.quantize_notes",
    "modify.transpose_notes",
    "modify.velocity_notes",
    "modify.move_notes",
    "modify.length_notes",
    "modify.humanize_notes",
    "modify.thin_notes",
    "marker.rename",
    "marker.remove",
    "transport.insert_tempo",
    "transport.insert_meter",
    "transport.set_tempo",
    "transport.set_meter",
    "transport.remove_tempo",
    "transport.remove_meter",
    "marker.move",
];

/// The chores that change a tempo or meter map: each waits for Stop
/// while recording (slice s88 final review I1; gap slice Task 11).
pub const MAP_CHORES: &[&str] = &[
    "transport.insert_tempo",
    "transport.insert_meter",
    "transport.set_tempo",
    "transport.set_meter",
    "transport.remove_tempo",
    "transport.remove_meter",
];

fn bad(message: impl Into<String>) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

fn int(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<Option<i64>, VizError> {
    match args.iter().find(|(n, _)| n == name) {
        None => Ok(None),
        Some((_, ArgValue::Int(i))) => Ok(Some(*i)),
        Some(_) => Err(bad(format!("{id}: `{name}` must be a whole number"))),
    }
}

fn need_int(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<i64, VizError> {
    int(id, args, name)?.ok_or_else(|| bad(format!("{id}: give `{name}`")))
}

fn need_text<'a>(
    id: &str,
    args: &'a [(String, ArgValue)],
    name: &str,
) -> Result<&'a str, VizError> {
    match args.iter().find(|(n, _)| n == name) {
        Some((_, ArgValue::Text(t))) => Ok(t),
        _ => Err(bad(format!("{id}: give `{name}` as text"))),
    }
}

fn flag(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<bool, VizError> {
    match args.iter().find(|(n, _)| n == name) {
        None => Ok(false),
        Some((_, ArgValue::Flag(f))) => Ok(*f),
        Some(_) => Err(bad(format!("{id}: `{name}` is true or false"))),
    }
}

fn opt_text<'a>(
    id: &str,
    args: &'a [(String, ArgValue)],
    name: &str,
) -> Result<Option<&'a str>, VizError> {
    match args.iter().find(|(n, _)| n == name) {
        None => Ok(None),
        Some((_, ArgValue::Text(t))) => Ok(Some(t)),
        Some(_) => Err(bad(format!("{id}: give `{name}` as text"))),
    }
}

/// `limit` or `compress`: two velocities "a,b", 1 to 127, `a` not above
/// `b`, on the 16-bit scale.
fn velocity_pair(id: &str, name: &str, text: &str) -> Result<(i64, i64), VizError> {
    let pair = core_control::co_producer::whole_numbers(text)
        .map_err(|m| bad(format!("{id}: `{name}`: {m}")))?;
    match pair.as_slice() {
        [a, b] if (1..=127).contains(a) && (1..=127).contains(b) && a <= b => {
            let up = |v: i64| {
                i64::from(crate::input::upscale_velocity(
                    u8::try_from(v).unwrap_or(127),
                ))
            };
            Ok((up(*a), up(*b)))
        }
        _ => Err(bad(format!(
            "{id}: `{name}` is two velocities, 1 to 127, the first not above the second"
        ))),
    }
}

/// The largest tick amount, as the registry's.
const MAX_TICK: i64 = 1 << 40;

fn out_of_range(id: &str, name: &str) -> VizError {
    bad(format!("{id}: `{name}` is out of range"))
}

fn seq_of(id: &str, args: &[(String, ArgValue)]) -> Result<SeqId, VizError> {
    let seq = need_int(id, args, "seq")?;
    u64::try_from(seq)
        .map(SeqId)
        .map_err(|_| out_of_range(id, "seq"))
}

/// A note chore's tracks and its optional `[start, end)`.
type Target = (Vec<LaneId>, Option<(Tick, Tick)>);

/// The note target (Ruling 2): `lanes` and the optional `[start, end)`.
fn target(id: &str, args: &[(String, ArgValue)]) -> Result<Target, VizError> {
    let lanes = id_list(need_text(id, args, "lanes")?)
        .map_err(|m| bad(format!("{id}: `lanes`: {m}")))?
        .into_iter()
        .map(LaneId)
        .collect();
    let range = match (int(id, args, "start")?, int(id, args, "end")?) {
        (None, None) => None,
        (Some(start), Some(end)) if start >= 0 && end > start => Some((Tick(start), Tick(end))),
        (Some(_), Some(_)) => return Err(bad(format!("{id}: `end` must be after `start`"))),
        _ => {
            return Err(bad(format!(
                "{id}: give `start` and `end` together, or neither"
            )));
        }
    };
    Ok((lanes, range))
}

/// Whether a pattern and no note is on `lane` in `range`.
fn only_a_pattern(doc: &Document, seq: SeqId, lane: LaneId, range: Option<(Tick, Tick)>) -> bool {
    let (start, end) = range.unwrap_or((Tick(i64::MIN), Tick(i64::MAX)));
    let notes = crate::translate::midi::notes_in(doc, seq, lane, start, end, None);
    notes.is_ok_and(|n| n.is_empty())
        && crate::translate::pattern::meets(doc, seq, lane, range, None)
}

/// Whether a pattern plays where note chore `id` changes notes.
pub(crate) fn meets_pattern(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<bool, VizError> {
    let seq = seq_of(id, args)?;
    let (lanes, range) = target(id, args)?;
    let mut lanes = lanes.into_iter();
    Ok(lanes.any(|l| crate::translate::pattern::meets(doc, seq, l, range, None)))
}

fn note_modify(id: &str, args: &[(String, ArgValue)], floor: Tick) -> Result<Modify, VizError> {
    match id {
        "modify.quantize_notes" => {
            let grid = need_text(id, args, "grid")?;
            let ticks = GRIDS
                .iter()
                .find(|(n, _)| *n == grid)
                .map(|(_, t)| *t)
                .ok_or_else(|| bad(format!("{id}: `grid` is not one of the grids")))?;
            let strength = int(id, args, "strength")?.unwrap_or(100);
            let strength = u8::try_from(strength)
                .ok()
                .filter(|s| (1..=100).contains(s))
                .ok_or_else(|| out_of_range(id, "strength"))?;
            let Some(groove) = opt_text(id, args, "groove")? else {
                return Ok(Modify::Quantize(Quantize::Grid {
                    grid: Tick(ticks),
                    strength,
                }));
            };
            let offsets = core_control::co_producer::whole_numbers(groove)
                .map_err(|m| bad(format!("{id}: `groove`: {m}")))?;
            if !(1..=16).contains(&offsets.len()) || offsets.iter().any(|o| o.abs() > 15_360) {
                return Err(out_of_range(id, "groove"));
            }
            Ok(Modify::Quantize(Quantize::Groove {
                grid: Tick(ticks),
                offsets: offsets.into_iter().map(Tick).collect(),
                strength,
            }))
        }
        "modify.move_notes" => {
            let ticks = need_int(id, args, "ticks")?;
            if ticks == 0 || ticks.abs() > MAX_TICK {
                return Err(out_of_range(id, "ticks"));
            }
            Ok(Modify::Move { delta: Tick(ticks) })
        }
        "modify.length_notes" => {
            let amount = int(id, args, "amount")?;
            let op = need_text(id, args, "op")?;
            match (op, amount) {
                ("legato", None) => Ok(Modify::Legato),
                ("legato", Some(_)) => Err(bad(format!("{id}: legato takes no `amount`"))),
                ("set" | "add" | "scale", None) => Err(bad(format!("{id}: give `amount`"))),
                ("set", Some(a)) if (1..=MAX_TICK).contains(&a) => {
                    Ok(Modify::Duration(DurationOp::Set(Tick(a))))
                }
                ("add", Some(a)) if a != 0 && a.abs() <= MAX_TICK => Ok(Modify::Change {
                    target: ValueTarget::Duration,
                    op: ChangeOp::Add,
                    amount: Amount::Constant { value: a },
                }),
                ("scale", Some(a)) if (10..=400).contains(&a) => Ok(Modify::Duration(
                    DurationOp::ScalePercent(u32::try_from(a).unwrap_or(100)),
                )),
                ("set" | "add" | "scale", Some(_)) => Err(out_of_range(id, "amount")),
                _ => Err(bad(format!("{id}: `op` is set, add, scale or legato"))),
            }
        }
        "modify.humanize_notes" => {
            let timing = need_int(id, args, "timing_ticks")?;
            let velocity = need_int(id, args, "velocity")?;
            let seed = int(id, args, "seed")?.unwrap_or(0);
            if !(0..=15_360).contains(&timing) {
                return Err(out_of_range(id, "timing_ticks"));
            }
            if !(0..=127).contains(&velocity) {
                return Err(out_of_range(id, "velocity"));
            }
            if timing == 0 && velocity == 0 {
                return Err(bad(format!(
                    "{id}: give a `timing_ticks` or a `velocity` above 0"
                )));
            }
            Ok(Modify::Humanize {
                timing: Tick(timing),
                velocity: u16::try_from(velocity << 9).unwrap_or(u16::MAX),
                seed: u64::try_from(seed).map_err(|_| out_of_range(id, "seed"))?,
                floor,
            })
        }
        "modify.thin_notes" => {
            let keep_every = int(id, args, "keep_every")?.unwrap_or(2);
            let keep_every = u32::try_from(keep_every)
                .ok()
                .filter(|k| (2..=64).contains(k))
                .ok_or_else(|| out_of_range(id, "keep_every"))?;
            Ok(Modify::ThinNotes { keep_every })
        }
        "modify.transpose_notes" => {
            let semitones = i8::try_from(need_int(id, args, "semitones")?)
                .ok()
                .filter(|s| (-48..=48).contains(s) && *s != 0)
                .ok_or_else(|| out_of_range(id, "semitones"))?;
            Ok(Modify::Transpose(Transpose::Interval { semitones }))
        }
        _ => {
            let release = flag(id, args, "release")?;
            let target = if release {
                ValueTarget::ReleaseVelocity
            } else {
                ValueTarget::Velocity
            };
            let limit = opt_text(id, args, "limit")?;
            let compress = opt_text(id, args, "compress")?;
            let explicit =
                int(id, args, "amount")?.is_some() || opt_text(id, args, "op")?.is_some();
            if [limit.is_some(), compress.is_some(), explicit]
                .iter()
                .filter(|g| **g)
                .count()
                > 1
            {
                return Err(bad(format!(
                    "{id}: give `op` and `amount`, or `limit`, or `compress`, not more"
                )));
            }
            let change = |op| Modify::Change {
                target,
                op,
                amount: Amount::Constant { value: 0 },
            };
            if let Some(t) = limit {
                let (min, max) = velocity_pair(id, "limit", t)?;
                return Ok(change(ChangeOp::Limit { min, max }));
            }
            if let Some(t) = compress {
                let (low, high) = velocity_pair(id, "compress", t)?;
                return Ok(change(ChangeOp::Compress { low, high }));
            }
            let amount = need_int(id, args, "amount")?;
            if release {
                let (op, value) = match need_text(id, args, "op")? {
                    "set" => (
                        ChangeOp::Set,
                        u8::try_from(amount)
                            .ok()
                            .filter(|a| (1..=127).contains(a))
                            .map(|a| i64::from(crate::input::upscale_velocity(a))),
                    ),
                    "add" => (
                        ChangeOp::Add,
                        ((-126..=126).contains(&amount) && amount != 0).then_some(amount << 9),
                    ),
                    "scale" => (
                        ChangeOp::Scale,
                        (10..=400).contains(&amount).then_some(amount),
                    ),
                    _ => return Err(bad(format!("{id}: `op` is set, add or scale"))),
                };
                return Ok(Modify::Change {
                    target,
                    op,
                    amount: Amount::Constant {
                        value: value.ok_or_else(|| out_of_range(id, "amount"))?,
                    },
                });
            }
            let op = match need_text(id, args, "op")? {
                "set" => u8::try_from(amount)
                    .ok()
                    .filter(|a| (1..=127).contains(a))
                    .map(|a| ValueOp::Set(u32::from(crate::input::upscale_velocity(a)))),
                "add" => ((-126..=126).contains(&amount) && amount != 0)
                    .then_some(ValueOp::Add(amount << 9)),
                "scale" => u32::try_from(amount)
                    .ok()
                    .filter(|a| (10..=400).contains(a))
                    .map(ValueOp::ScalePercent),
                _ => return Err(bad(format!("{id}: `op` is set, add or scale"))),
            };
            Ok(Modify::Velocity(
                op.ok_or_else(|| out_of_range(id, "amount"))?,
            ))
        }
    }
}

/// The earliest tick content may start at in `seq`: `-start_offset` (0 for
/// a sequence the song lacks).
fn floor_of(doc: &Document, seq: SeqId) -> Tick {
    doc.sequence(seq)
        .map(|s| Tick(-s.start_offset.0))
        .unwrap_or(Tick(0))
}

/// Refuses a `modify.move_notes` that would put a note of `lanes` in
/// `range` before the sequence's pickup (`-start_offset`).
fn check_move(
    doc: &Document,
    seq: SeqId,
    lanes: &[LaneId],
    range: Option<(Tick, Tick)>,
    ticks: i64,
) -> Result<(), VizError> {
    let floor = floor_of(doc, seq).0;
    let Ok(s) = doc.sequence(seq) else {
        return Ok(());
    };
    for lane in lanes {
        let Some(take) = s.lane(*lane).and_then(|l| l.active()) else {
            continue;
        };
        for e in take.events.values() {
            let inside = range.is_none_or(|(a, b)| e.tick >= a && e.tick < b);
            if matches!(e.body, core_model::event::EventBody::Note { .. })
                && inside
                && e.tick.0.saturating_add(ticks) < floor
            {
                return Err(bad(
                    "modify.move_notes: `ticks` would move a note before the start of the song",
                ));
            }
        }
    }
    Ok(())
}

/// A 1-based marker `index` of `markers`, as a position: `Model`
/// "Sequence <seq> has N markers." past the end.
fn marker_at(
    id: &str,
    args: &[(String, ArgValue)],
    seq: SeqId,
    markers: &[Marker],
) -> Result<usize, VizError> {
    let index = need_int(id, args, "index")?;
    usize::try_from(index)
        .ok()
        .and_then(|i| i.checked_sub(1))
        .filter(|i| *i < markers.len())
        .ok_or_else(|| {
            let n = markers.len();
            bad(format!(
                "Sequence {} has {n} marker{}.",
                seq.0,
                if n == 1 { "" } else { "s" }
            ))
        })
}

/// An insert's `tick`: given (the app fills it in), and not before bar 1.
fn insert_tick(id: &str, args: &[(String, ArgValue)]) -> Result<Tick, VizError> {
    let tick = need_int(id, args, "tick")?;
    if tick < 0 {
        return Err(out_of_range(id, "tick"));
    }
    Ok(Tick(tick))
}

/// Insert Tempo Change (slice s88 Task 10b): a point at `tick`, with no
/// ramp (or with the segment `shape` named), at `bpm` or else at the tempo of the last point at or before
/// `tick` (the List's rule). With `bpm`, a point already at `tick` takes
/// it; without, that is refused.
fn insert_tempo(
    id: &str,
    args: &[(String, ArgValue)],
    seq: SeqId,
    map: &TempoMap,
) -> Result<Command, VizError> {
    let tick = insert_tick(id, args)?;
    let bpm = bpm_arg(id, args)?;
    let shape = shape_arg(id, args)?;
    let mut points: Vec<TempoPoint> = map.points().iter().copied().collect();
    match (points.iter_mut().find(|p| p.tick == tick), bpm) {
        (Some(p), Some(bpm)) => {
            p.bpm = bpm;
            if let Some(shape) = shape {
                p.shape = shape;
            }
        }
        (Some(_), None) => return Err(bad("There is already a tempo change there.")),
        (None, _) => {
            let in_force = points
                .iter()
                .rev()
                .find(|p| p.tick <= tick)
                .map_or(Bpm::whole(120), |p| p.bpm);
            let at = points.partition_point(|p| p.tick < tick);
            let mut point = TempoPoint::hold(tick, bpm.unwrap_or(in_force));
            if let Some(shape) = shape {
                point.shape = shape;
            }
            points.insert(at, point);
        }
    }
    Ok(Command::Sequence(SequenceCmd::SetTempo {
        seq,
        tempo: TempoMap::new(points)?,
    }))
}

/// Insert Meter Change (slice s88 Task 10b): an entry on the barline at
/// or after `tick`, with `meter` or else the meter in force there, and the
/// key in force there. A barline that has one already is
/// [`METER_TAKEN`].
fn insert_meter(
    id: &str,
    args: &[(String, ArgValue)],
    seq: SeqId,
    map: &MeterMap,
) -> Result<Command, VizError> {
    let tick = insert_tick(id, args)?;
    let at = map.barline_at_or_after(tick);
    let in_force = map.entry_at(at);
    let meter = match args.iter().find(|(n, _)| n == "meter") {
        None => in_force.meter,
        Some((_, ArgValue::Text(t))) => {
            let (num, den) = core_control::starter::meter_text(t)
                .map_err(|m| bad(format!("{id}: `meter` {m}")))?;
            Meter { num, den }
        }
        Some(_) => return Err(bad(format!("{id}: give `meter` as text"))),
    };
    let mut entries: Vec<MeterEntry> = map.entries().iter().copied().collect();
    if entries.iter().any(|e| e.tick == at) {
        return Err(bad(METER_TAKEN));
    }
    let i = entries.partition_point(|e| e.tick < at);
    entries.insert(
        i,
        MeterEntry {
            tick: at,
            meter,
            key: in_force.key,
        },
    );
    Ok(Command::Sequence(SequenceCmd::SetMeter {
        seq,
        meter: MeterMap::new(entries)?,
    }))
}

/// A 0-based tempo point or meter entry `index` into a map of `n`
/// (gap slice Task 11): `Model` naming `index` past the end.
fn map_index(
    id: &str,
    args: &[(String, ArgValue)],
    n: usize,
    what: &str,
) -> Result<usize, VizError> {
    let index = need_int(id, args, "index")?;
    usize::try_from(index)
        .ok()
        .filter(|i| *i < n)
        .ok_or_else(|| {
            bad(format!(
                "{id}: `index` is 0 to {}: the sequence has {n} {what}{}",
                n.saturating_sub(1),
                if n == 1 { "" } else { "s" }
            ))
        })
}

/// A `bpm` text as milli-BPM, checked as Insert Tempo Change checks it.
fn bpm_arg(id: &str, args: &[(String, ArgValue)]) -> Result<Option<Bpm>, VizError> {
    opt_text(id, args, "bpm")?
        .map(|t| {
            let v = core_control::registry::stems_tempo(t)
                .map_err(|m| bad(format!("{id}: `bpm` {m}")))?;
            // 5 to 999: always a u32.
            Ok(Bpm((v * 1000.0).round() as u32))
        })
        .transpose()
}

/// A `shape` text as the segment shape it names.
fn shape_arg(
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<Option<core_model::shape::SegmentShape>, VizError> {
    opt_text(id, args, "shape")?
        .map(|t| {
            crate::creative::shape_named(t)
                .ok_or_else(|| bad(format!("{id}: {}", core_control::registry::SHAPE_REFUSED)))
        })
        .transpose()
}

/// Change Tempo (gap slice Task 11): point `index` takes `bpm`, moves to
/// `tick` and takes `shape`, each kept when not given; at least one is
/// given. The first point stays at the start; a point can't land on
/// another's tick.
fn set_tempo(
    id: &str,
    args: &[(String, ArgValue)],
    seq: SeqId,
    map: &TempoMap,
) -> Result<Command, VizError> {
    let mut points: Vec<TempoPoint> = map.points().iter().copied().collect();
    let i = map_index(id, args, points.len(), "tempo point")?;
    let bpm = bpm_arg(id, args)?;
    let shape = shape_arg(id, args)?;
    let tick = match int(id, args, "tick")? {
        Some(t) if t < 0 => return Err(out_of_range(id, "tick")),
        t => t.map(Tick),
    };
    if bpm.is_none() && tick.is_none() && shape.is_none() {
        return Err(bad(format!(
            "{id}: {}",
            core_control::registry::SET_TEMPO_NEEDS
        )));
    }
    if let Some(t) = tick {
        if i == 0 && t != Tick::ZERO {
            return Err(bad(format!(
                "{id}: `tick`: the first tempo stays at the start of the song"
            )));
        }
        if points
            .iter()
            .enumerate()
            .any(|(j, p)| j != i && p.tick == t)
        {
            return Err(bad(format!(
                "{id}: `tick`: there is already a tempo change there"
            )));
        }
    }
    let mut point = points.remove(i);
    if let Some(bpm) = bpm {
        point.bpm = bpm;
    }
    if let Some(shape) = shape {
        point.shape = shape;
    }
    if let Some(t) = tick {
        point.tick = t;
    }
    let at = points.partition_point(|p| p.tick < point.tick);
    points.insert(at, point);
    Ok(Command::Sequence(SequenceCmd::SetTempo {
        seq,
        tempo: TempoMap::new(points)?,
    }))
}

/// Change Meter (gap slice Task 11): entry `index` takes `meter`, its
/// tick and key kept. A later change it leaves off a barline is refused.
fn set_meter(
    id: &str,
    args: &[(String, ArgValue)],
    seq: SeqId,
    map: &MeterMap,
) -> Result<Command, VizError> {
    let mut entries: Vec<MeterEntry> = map.entries().iter().copied().collect();
    let i = map_index(id, args, entries.len(), "meter entry")?;
    let (num, den) = core_control::starter::meter_text(need_text(id, args, "meter")?)
        .map_err(|m| bad(format!("{id}: `meter` {m}")))?;
    if let Some(e) = entries.get_mut(i) {
        e.meter = Meter { num, den };
    }
    Ok(Command::Sequence(SequenceCmd::SetMeter {
        seq,
        meter: MeterMap::new(entries).map_err(|_| bad(METER_OFF_BARLINE))?,
    }))
}

/// Remove Tempo Change or Remove Meter Change (gap slice Task 11): point
/// or entry `index`, never the first.
fn remove_map_point(
    id: &str,
    args: &[(String, ArgValue)],
    seq: SeqId,
    s: &core_model::sequence::Sequence,
) -> Result<Command, VizError> {
    if id == "transport.remove_tempo" {
        let mut points: Vec<TempoPoint> = s.tempo.points().iter().copied().collect();
        let i = map_index(id, args, points.len(), "tempo point")?;
        if i == 0 {
            return Err(bad(FIRST_TEMPO_STAYS));
        }
        points.remove(i);
        return Ok(Command::Sequence(SequenceCmd::SetTempo {
            seq,
            tempo: TempoMap::new(points)?,
        }));
    }
    let mut entries: Vec<MeterEntry> = s.meter.entries().iter().copied().collect();
    let i = map_index(id, args, entries.len(), "meter entry")?;
    if i == 0 {
        return Err(bad(FIRST_METER_STAYS));
    }
    entries.remove(i);
    Ok(Command::Sequence(SequenceCmd::SetMeter {
        seq,
        meter: MeterMap::new(entries).map_err(|_| bad(METER_OFF_BARLINE))?,
    }))
}

/// The core-model command for one of [`CHORE_IDS`], built from `doc`
/// (markers need it). `Model` for an unknown ID, a missing or wrong
/// argument, a sequence `doc` lacks, a marker index past the end, or a
/// marker that is already there.
pub fn command_for(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<Command, VizError> {
    if !CHORE_IDS.contains(&id) {
        return Err(bad(format!(
            "{} is not a note or marker chore.",
            core_model::diff::shown_name(id)
        )));
    }
    let seq = seq_of(id, args)?;
    if id.starts_with("modify.") {
        let (mut lanes, range) = target(id, args)?;
        // A track where only a pattern plays has nothing to change.
        lanes.retain(|l| !only_a_pattern(doc, seq, *l, range));
        if lanes.is_empty() {
            return Err(bad(crate::translate::pattern::IT_IS_A_PATTERN));
        }
        if id == "modify.move_notes" {
            check_move(doc, seq, &lanes, range, need_int(id, args, "ticks")?)?;
        }
        return Ok(Command::ModifyNotes {
            seq,
            lanes,
            range,
            modify: note_modify(id, args, floor_of(doc, seq))?,
        });
    }
    let s = doc
        .sequence(seq)
        .map_err(|_| bad(format!("There is no sequence {}.", seq.0)))?;
    match id {
        "transport.insert_tempo" => return insert_tempo(id, args, seq, &s.tempo),
        "transport.insert_meter" => return insert_meter(id, args, seq, &s.meter),
        "transport.set_tempo" => return set_tempo(id, args, seq, &s.tempo),
        "transport.set_meter" => return set_meter(id, args, seq, &s.meter),
        "transport.remove_tempo" | "transport.remove_meter" => {
            return remove_map_point(id, args, seq, s);
        }
        _ => {}
    }
    let mut markers: Vec<Marker> = s.markers.iter().cloned().collect();
    match id {
        "marker.add" => {
            let tick = need_int(id, args, "tick")?;
            if tick < 0 {
                return Err(out_of_range(id, "tick"));
            }
            let name = need_text(id, args, "name")?.to_string();
            let tick = Tick(tick);
            if markers.iter().any(|m| m.tick == tick && m.name == name) {
                return Err(bad(format!(
                    "There is already a marker \"{}\" there.",
                    core_model::diff::shown_name(&name)
                )));
            }
            // Sorted by tick, a new one after those already at its tick.
            let at = markers
                .iter()
                .position(|m| m.tick > tick)
                .unwrap_or(markers.len());
            markers.insert(at, Marker { tick, name });
        }
        "marker.rename" => {
            let i = marker_at(id, args, seq, &markers)?;
            let name = need_text(id, args, "name")?.to_string();
            if let Some(m) = markers.get_mut(i) {
                m.name = name;
            }
        }
        // Gap slice Task 11: after those already at its new tick, as a
        // new one goes.
        "marker.move" => {
            let i = marker_at(id, args, seq, &markers)?;
            let tick = need_int(id, args, "tick")?;
            if tick < 0 {
                return Err(out_of_range(id, "tick"));
            }
            let mut m = markers.remove(i);
            m.tick = Tick(tick);
            let at = markers
                .iter()
                .position(|n| n.tick > m.tick)
                .unwrap_or(markers.len());
            markers.insert(at, m);
        }
        _ => {
            let i = marker_at(id, args, seq, &markers)?;
            markers.remove(i);
        }
    }
    Ok(Command::Sequence(SequenceCmd::SetMarkers {
        seq,
        markers: markers.into_iter().collect(),
    }))
}

/// The undo label a chore's step gets outside a request: the marker
/// commands' own (Ruling 4), else the modification's (Ruling 2).
pub fn label(id: &str, cmd: &Command) -> String {
    match id {
        "marker.add" => "Add Marker".into(),
        "marker.rename" => "Rename Marker".into(),
        "marker.remove" => "Remove Marker".into(),
        "transport.insert_tempo" => "Insert Tempo Change".into(),
        "transport.insert_meter" => "Insert Meter Change".into(),
        "transport.set_tempo" => "Change Tempo".into(),
        "transport.set_meter" => "Change Meter".into(),
        "transport.remove_tempo" => "Remove Tempo Change".into(),
        "transport.remove_meter" => "Remove Meter Change".into(),
        "marker.move" => "Move Marker".into(),
        _ => cmd.name().into(),
    }
}

/// Insert Meter Change where the barline already has a meter change
/// (slice s88 Task 10b; the List's own refusal too).
pub const METER_TAKEN: &str = "There is already a meter change at the next barline.";

/// Remove Tempo Change on the first point (gap slice Task 11).
pub const FIRST_TEMPO_STAYS: &str =
    "The first tempo can't be removed; change it with transport.set_tempo.";

/// Remove Meter Change on the first entry (gap slice Task 11).
pub const FIRST_METER_STAYS: &str =
    "The first meter can't be removed; change it with transport.set_meter.";

/// A meter edit that would leave a later meter change off a barline (gap
/// slice Task 11).
pub const METER_OFF_BARLINE: &str =
    "That would leave a later meter change off a barline: change or remove that one first.";

/// Stems with no strip that plays audio (Ruling 1).
pub const NOTHING_TO_BOUNCE: &str = "There is nothing to bounce: no strip plays audio.";

/// One export chore as the app runs it (plan 8c Ruling 1): the new, empty
/// dated folder, and the command the menu runs with its arguments.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExportPlanRow {
    /// The new dated folder, made empty.
    pub folder: String,
    /// The registry command the menu runs.
    pub id: String,
    /// Its arguments, in registry order. Never `replace`, `dry_run` or
    /// `add_to_project`.
    pub args: Vec<ControlArg>,
}

fn text_arg(name: &str, value: String) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Text { value },
    }
}

fn shown_path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Ruling 1's table: the command and its arguments for `what` into
/// `folder`, with `song` the cleaned song name.
fn export_command(
    what: ExportWhat,
    folder: &Path,
    song: &str,
    strips: Option<String>,
) -> Result<(&'static str, Vec<ControlArg>), VizError> {
    let file = |ext: &str| text_arg("path", shown_path(&folder.join(format!("{song}.{ext}"))));
    let into = || text_arg("path", shown_path(folder));
    Ok(match what {
        ExportWhat::Stems => {
            let mut args = vec![text_arg("source", "stems".into())];
            args.extend(strips.map(|s| text_arg("strips", s)));
            args.push(into());
            ("file.bounce", args)
        }
        ExportWhat::Mix => (
            "file.bounce",
            vec![text_arg("source", "mix".into()), file("wav")],
        ),
        ExportWhat::Midi => ("file.export_midi", vec![file("mid")]),
        ExportWhat::Dawproject => ("file.export_dawproject", vec![file("dawproject")]),
        ExportWhat::Aaf => ("file.export_aaf", vec![into()]),
        ExportWhat::OtherDaw => {
            let mut args = vec![into()];
            args.extend(strips.map(|s| text_arg("strips", s)));
            ("file.export_for_daw", args)
        }
        ExportWhat::Selection => {
            return Err(bad(
                "Bounce a selection with export_folder and file_bounce.",
            ));
        }
    })
}

/// The strips the plan names, as `strips`' text: the given ones (each in
/// `doc`), else for stems For Another DAW's defaults for `seq`; none for
/// another DAW's export with none given, nor for any other `what`.
fn plan_strips(
    doc: &Document,
    seq: Option<SeqId>,
    what: ExportWhat,
    strips: Option<&[u64]>,
) -> Result<Option<String>, VizError> {
    let ids: Vec<u64> = match (what, strips) {
        (ExportWhat::Stems | ExportWhat::OtherDaw, Some(given)) => {
            if given.len() > core_control::co_producer::MAX_IDS {
                return Err(bad(format!(
                    "`strips`: give at most {} IDs",
                    core_control::co_producer::MAX_IDS
                )));
            }
            let joined: Vec<String> = given.iter().map(u64::to_string).collect();
            let ids = id_list(&joined.join(",")).map_err(|m| bad(format!("`strips`: {m}")))?;
            for id in &ids {
                if doc.mixer().strip(StripId(*id)).is_err() {
                    return Err(bad(format!("There is no strip {id}.")));
                }
            }
            ids
        }
        (_, Some(_)) => return Err(bad("strips is only for stems and other_daw.")),
        (ExportWhat::Stems, None) => {
            let seq = seq.ok_or_else(|| bad(NOTHING_TO_BOUNCE))?;
            let ids: Vec<u64> = core_io::for_daw::default_strips(doc, seq)
                .map_err(|e| bad(e.to_string()))?
                .into_iter()
                .map(|s| s.0)
                .collect();
            if ids.is_empty() {
                return Err(bad(NOTHING_TO_BOUNCE));
            }
            ids
        }
        _ => return Ok(None),
    };
    let text: Vec<String> = ids.iter().map(u64::to_string).collect();
    Ok(Some(text.join(",")))
}

/// `args` as the registry hands them back.
fn as_rows(args: Vec<(String, ArgValue)>) -> Vec<ControlArg> {
    args.into_iter()
        .map(|(name, v)| ControlArg {
            name,
            value: match v {
                ArgValue::Text(value) => ControlValue::Text { value },
                ArgValue::Flag(value) => ControlValue::Flag { value },
                ArgValue::Int(value) => ControlValue::Int { value },
            },
        })
        .collect()
}

fn refused(e: core_control::ControlError) -> VizError {
    bad(e.message)
}

/// The planned command's output path and its rule.
fn planned_output(id: &str, args: &[(String, ArgValue)]) -> Result<(String, Output), VizError> {
    let rule = output(id, args).ok_or_else(|| bad(format!("{id} writes no file.")))?;
    let path = args
        .iter()
        .find_map(|(n, v)| match (n.as_str(), v) {
            ("path", ArgValue::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .ok_or_else(|| bad(format!("{id} has no path.")))?;
    Ok((path, rule))
}

/// Ruling 1: works out the whole export before it makes anything, so a
/// refusal leaves no folder behind. `parent` (found by 8b Ruling 6's
/// order) must pass the Co-Producer check for a folder to export into;
/// the strips are worked out (given, else the defaults for `seq`); the
/// menu's command is built for a folder "<song> — <what> — <date>" in
/// `parent` and validated by the registry. Only then is the folder made
/// (never replacing one), and the planned path checked again by
/// `check_output` now that it is there; a refusal then removes the new,
/// still empty folder. `Model` for every refusal.
pub(crate) fn export_plan(
    doc: &Document,
    seq: Option<SeqId>,
    what: ExportWhat,
    parent: &Path,
    song: &str,
    date: &str,
    strips: Option<&[u64]>,
) -> Result<ExportPlanRow, VizError> {
    if what == ExportWhat::Selection {
        return Err(bad(
            "Bounce a selection with export_folder and file_bounce.",
        ));
    }
    if !crate::notes::check_date(date) {
        return Err(bad("An export folder's date is \"YYYY-MM-DD\"."));
    }
    check_output(parent, Output::IntoFolder).map_err(refused)?;
    let strips = plan_strips(doc, seq, what, strips)?;
    let name = crate::notes::clean_song(song);
    let planned = parent.join(crate::notes::export_folder_name(song, what, date));
    let (id, args) = export_command(what, &planned, &name, strips.clone())?;
    let checked = crate::co_producer::validated(id, &args)?;
    planned_output(id, &checked)?;
    let folder = crate::notes::make_export_folder(parent, song, what, date)?;
    // The folder made may be numbered: the command names it.
    let (id, args) = export_command(what, &folder, &name, strips)?;
    let made = crate::co_producer::validated(id, &args).and_then(|checked| {
        let (path, rule) = planned_output(id, &checked)?;
        check_output(Path::new(&path), rule).map_err(refused)?;
        Ok(checked)
    });
    match made {
        Ok(checked) => Ok(ExportPlanRow {
            folder: shown_path(&folder),
            id: id.into(),
            args: as_rows(checked),
        }),
        Err(e) => {
            // Only an empty folder is removed: it is the one just made.
            let _ = std::fs::remove_dir(&folder);
            Err(e)
        }
    }
}
