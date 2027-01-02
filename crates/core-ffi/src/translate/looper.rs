//! The looper's changes to the song (looper plan Task 10): undoing and
//! redoing a layer, Reverse, Half, the length, the level, the output and the
//! options.
//! The session runs them ([`Session::looper_change`]) as Co-Producer's
//! preview builds them. Its presses and clears act on the running looper and
//! are no model edits: `crate::co_producer_branches` describes those.
//!
//! [`Session::looper_change`]: crate::session::Session::looper_change

use super::args::{model, need_id, need_int, need_text, opt_db, opt_id, opt_int};
use crate::error::VizError;
use crate::looper::ON_MASTER;
use crate::mixer_chores::PluginLookup;
use core_control::registry::ArgValue;
use core_model::command::{Command, LoopChange, LooperCmd};
use core_model::diff::shown_name;
use core_model::document::Document;
use core_model::ids::{PluginInstanceId, SeqId, StripId};
use core_model::looper::{LoopRow, LoopSet, LoopStopAt, LoopUnit, is_looper};
use core_model::mixer::Output;
use core_model::mixer_rules::loop_outputs;

type Args = [(String, ArgValue)];

/// The looper `slot` names, and its loops: a new looper's if it has none.
pub(crate) fn looper_of(
    doc: &Document,
    id: &str,
    args: &Args,
) -> Result<(PluginInstanceId, LoopSet), VizError> {
    let slot = PluginInstanceId(need_id(id, args, "slot")?);
    let held = doc.plugin_slot(slot).filter(|p| is_looper(&p.plugin));
    let held = held.ok_or_else(|| model(format!("{id}: `slot` names no looper")))?;
    let set = held.looper.as_deref().cloned();
    Ok((slot, set.unwrap_or_else(|| LoopSet::new(SeqId(0)))))
}

/// The loop `loop` names, 0 for Loop 1.
pub(crate) fn loop_of(id: &str, args: &Args) -> Result<u8, VizError> {
    match need_int(id, args, "loop")? {
        1 => Ok(0),
        2 => Ok(1),
        _ => Err(model(format!("{id}: `loop` must be 1 or 2"))),
    }
}

/// The strip looper `slot` is on, whose loops can go elsewhere: not Master.
pub(crate) fn routable_strip(doc: &Document, slot: PluginInstanceId) -> Result<StripId, VizError> {
    let mixer = doc.mixer();
    let on = mixer.slots().find(|(_, p)| p.id == slot);
    match on {
        Some((strip, _)) if strip == mixer.master() => Err(model(ON_MASTER)),
        Some((strip, _)) => Ok(strip),
        None => Err(model("The looper is not in this song.")),
    }
}

/// The output that `to` and `bus` name for a loop of looper `slot`.
fn output_of(
    doc: &Document,
    id: &str,
    args: &Args,
    slot: PluginInstanceId,
) -> Result<Option<Output>, VizError> {
    let bus = opt_id(id, args, "bus")?;
    let to = match (need_text(id, args, "to")?, bus) {
        ("channel", None) => return Ok(None),
        ("master", None) => Output::Master,
        ("bus", Some(b)) => Output::Bus(StripId(b)),
        ("bus", None) => return Err(model(format!("{id}: give `bus`"))),
        ("channel" | "master", Some(_)) => {
            return Err(model(format!("{id}: `bus` goes only with `to` bus")));
        }
        _ => {
            return Err(model(format!("{id}: `to` must be channel, master or bus")));
        }
    };
    let strip = routable_strip(doc, slot)?;
    if to == Output::Bus(strip) {
        return Err(model("A loop cannot go to the channel it is on."));
    }
    let all = loop_outputs(doc.mixer(), strip);
    match (all.iter().find(|(o, _)| *o == to), to) {
        (Some((_, true)), _) => Ok(Some(to)),
        (Some(_), Output::Bus(b)) => {
            let name = shown_name(&doc.mixer().strip(b)?.name);
            Err(model(format!(
                "{name} feeds this channel, so a loop here cannot go to it."
            )))
        }
        _ => Err(model(format!("{id}: `bus` names no bus"))),
    }
}

/// What `id` changes of loop `l` of looper `slot`; none if it is so already.
fn change_of(
    doc: &Document,
    id: &str,
    args: &Args,
    slot: PluginInstanceId,
    l: &LoopRow,
) -> Result<Option<LoopChange>, VizError> {
    Ok(Some(match id {
        "looper.set_output" => {
            let to = output_of(doc, id, args, slot)?;
            if to == l.output {
                return Ok(None);
            }
            LoopChange::Output(to)
        }
        "looper.reverse" => LoopChange::Reverse(!l.reverse),
        "looper.half" => LoopChange::Half(!l.half),
        "looper.set_level" => {
            let db = opt_db(id, args, "db")?;
            let db = db.ok_or_else(|| model(format!("{id}: give `db` as text")))? as f32;
            if db == l.level_db {
                return Ok(None);
            }
            LoopChange::Level(db)
        }
        "looper.set_length" => {
            let unit = match need_text(id, args, "unit")? {
                "bars" => LoopUnit::Bars,
                "beats" => LoopUnit::Beats,
                "free" => LoopUnit::Free,
                _ => {
                    return Err(model(format!("{id}: `unit` must be bars, beats or free")));
                }
            };
            let count = opt_int(id, args, "count")?.unwrap_or(0);
            let count = u16::try_from(count)
                .map_err(|_| model(format!("{id}: `count` is out of range")))?;
            if (unit, count) == (l.unit, l.count) {
                return Ok(None);
            }
            LoopChange::Length { unit, count }
        }
        _ => return Err(model(format!("{id} is not a looper change."))),
    }))
}

/// `looper.set_option`: one option; the others stay.
fn options(
    id: &str,
    args: &Args,
    slot: PluginInstanceId,
    set: &LoopSet,
) -> Result<Vec<Command>, VizError> {
    let (option, value) = (
        need_text(id, args, "option")?,
        need_text(id, args, "value")?,
    );
    let bad = || model(format!("{id}: `value` does not fit {option}"));
    let on = || match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(bad()),
    };
    let mut new = (set.take_turns, set.stop_at, set.with_song);
    match option {
        "take_turns" => new.0 = on()?,
        "with_song" => new.2 = on()?,
        "stop_at" => {
            new.1 = match value {
                "now" => LoopStopAt::Now,
                "loop_end" => LoopStopAt::LoopEnd,
                "fade" => LoopStopAt::Fade,
                _ => return Err(bad()),
            }
        }
        _ => return Err(model(format!("{id}: `option` names no option"))),
    }
    if new == (set.take_turns, set.stop_at, set.with_song) {
        return Ok(vec![]);
    }
    let (take_turns, stop_at, with_song) = new;
    Ok(vec![Command::Looper(LooperCmd::SetOptions {
        slot,
        take_turns,
        stop_at,
        with_song,
    })])
}

/// The looper's changes.
pub(crate) fn change(
    doc: &Document,
    id: &str,
    args: &Args,
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (slot, set) = looper_of(doc, id, args)?;
    if id == "looper.set_option" {
        return options(id, args, slot, &set);
    }
    let loop_ = loop_of(id, args)?;
    let [one, two] = &set.loops;
    let l = if loop_ == 0 { one } else { two };
    let name = format!("Loop {}", loop_ + 1);
    let all = u16::try_from(l.layers.len()).unwrap_or(u16::MAX);
    let shown = match id {
        "looper.undo_layer" if l.shown > 1 => l.shown - 1,
        "looper.undo_layer" => return Err(model(format!("{name} has no layer to undo."))),
        "looper.redo_layer" if l.shown < all => l.shown + 1,
        "looper.redo_layer" => return Err(model(format!("{name} has no layer to redo."))),
        _ => {
            let change = change_of(doc, id, args, slot, l)?;
            let cmd = change.map(|change| {
                Command::Looper(LooperCmd::Set {
                    slot,
                    loop_,
                    change,
                })
            });
            return Ok(cmd.into_iter().collect());
        }
    };
    Ok(vec![Command::Looper(LooperCmd::ShowLayers {
        slot,
        loop_,
        shown,
    })])
}
