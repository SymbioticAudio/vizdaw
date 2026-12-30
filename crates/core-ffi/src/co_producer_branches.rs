//! Co-Producer's own preview branches (gap slice spec §12 C1, Task 17):
//! the commands that are not pure model edits, and the window layout's
//! marks and record modes, which are not the document. Each branch reads
//! its arguments, checks every target against the song (or the app's
//! plug-ins and surfaces), and says in words what the apply will do,
//! without running anything. Every row is the composer's work, so every
//! branch asks.
//!
//! Undo and Redo keep their branch in [`crate::co_producer`]: they run on
//! the preview's history clone.

use crate::co_producer::ChangeItemRow;
use crate::error::VizError;
use crate::translate::args::{
    id_list, model, need_flag, need_id, need_int, need_text, opt_id, opt_text,
};
use core_control::co_producer::Planned;
use core_control::registry::ArgValue;
use core_model::diff::{region_name, shown_name};
use core_model::document::Document;
use core_model::event::EventBody;
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{EventId, MediaId, PluginInstanceId, SeqId, StripId, VcaId};
use core_model::meter::MeterMap;
use core_model::time::Tick;
use std::path::Path;

/// The song-wide row's thing.
const SONG: &str = "The song";

/// The layout's time limit either side of 0 (the transport's marks keep
/// their ticks within it).
const TICK_LIMIT: i64 = 1 << 40;

fn row(thing: impl Into<String>, change: impl Into<String>) -> ChangeItemRow {
    ChangeItemRow {
        thing: thing.into(),
        change: change.into(),
        composers_work: true,
    }
}

/// What branch command `p` would do to `doc` (saved at `package`, if it
/// is), described without running it. `shown` is the sequence the
/// window's transport counts in: the punch range and locators are said
/// in its meter, as the transport shows them after the apply. Every row is the composer's work.
/// An id with no branch here, a bad argument or an unknown target is
/// `VizError::Model` naming the parameter.
pub fn branch_items(
    doc: &Document,
    package: Option<&Path>,
    shown: Option<SeqId>,
    p: &Planned,
) -> Result<Vec<ChangeItemRow>, VizError> {
    let id = p.id.as_str();
    let args = p.args.as_slice();
    Ok(match id {
        "file.save" => {
            let name = package.and_then(Path::file_name).ok_or_else(|| {
                model("The song has no file yet: ask the composer to save it (File › Save).")
            })?;
            vec![row(
                shown_name(&name.to_string_lossy()),
                "saved over the file on disk",
            )]
        }
        "media.convert" => vec![row(
            media_thing(doc, id, need_id(id, args, "media")?)?,
            "converted to the project's format (new files beside the originals)",
        )],
        "media.relink" => {
            let thing = media_thing(doc, id, need_id(id, args, "media")?)?;
            let path = need_text(id, args, "path")?;
            let file = Path::new(path)
                .file_name()
                .map(|n| shown_name(&n.to_string_lossy()))
                .ok_or_else(|| model(format!("{id}: `path` names no file")))?;
            vec![row(thing, format!("relinked to {file}"))]
        }
        "file.project_settings" => {
            let now = doc.settings().format;
            let then = project_format(id, args, now)?;
            vec![row(
                SONG,
                format!(
                    "project format {} → {}",
                    format_words(now),
                    format_words(then)
                ),
            )]
        }
        "region.normalize" => normalize(doc, id, args)?,
        "plugins.set_enabled" => {
            let name = plugin_name(id, need_text(id, args, "plugin")?)?;
            let how = if need_flag(id, args, "on")? {
                "turned on in every open song"
            } else {
                "turned off in every open song"
            };
            vec![row(format!("Plug-in \"{name}\""), how)]
        }
        "surface.add" => vec![row(surface_thing(need_text(id, args, "input")?), "added")],
        "surface.remove" => {
            let s = need_id(id, args, "surface")?;
            let unit = crate::surfaces::surface_list()
                .into_iter()
                .find(|u| u64::from(u.id) == s)
                .ok_or_else(|| model(format!("{id}: `surface` names no surface")))?;
            vec![row(surface_thing(&unit.input), "removed")]
        }
        "surface.unlearn" => vec![row(
            surface_thing("MIDI learn"),
            format!("control \"{}\" unlearned", unlearned(doc, id, args)?),
        )],
        "transport.set_overdub" => vec![row(
            SONG,
            if need_flag(id, args, "on")? {
                "overdub on"
            } else {
                "overdub off"
            },
        )],
        "transport.set_punch" => {
            let start = mark(id, args, "start")?;
            let end = mark(id, args, "end")?;
            if end <= start {
                return Err(model(format!("{id}: `end` must be after `start`")));
            }
            vec![row(
                SONG,
                format!(
                    "punch range set to {} to {}",
                    position(doc, shown, start),
                    position(doc, shown, end)
                ),
            )]
        }
        "locator.set" => {
            let n = locator(id, args)?;
            let tick = mark(id, args, "tick")?;
            vec![row(
                SONG,
                format!("locator {n} set to {}", position(doc, shown, tick)),
            )]
        }
        "locator.clear" => vec![row(SONG, format!("locator {} cleared", locator(id, args)?))],
        "looper.loop_1" | "looper.loop_2" | "looper.stop" | "looper.clear" | "looper.clear_all" => {
            vec![looper_press(doc, id, args)?]
        }
        _ => return Err(model(format!("Co-Producer cannot preview {id} yet."))),
    })
}

/// A press or a clear on a looper. What the press does depends on the loop
/// when it comes, and that can change while the sheet is up: the row's words
/// are true of every state the loop can be in (`core_dsp`'s looper rules).
/// A loop that has no layer in the song may have one that was just made,
/// whose file is still being written.
fn looper_press(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<ChangeItemRow, VizError> {
    let (slot, set) = crate::translate::looper::looper_of(doc, id, args)?;
    let mut slots = doc.mixer().slots();
    let strip = slots.find(|(_, p)| p.id == slot).map(|(strip, _)| strip);
    let strip = strip.and_then(|s| doc.mixer().strip(s).ok());
    let [one, two] = &set.loops;
    let pressed = |name: &str, l: &core_model::looper::LoopRow| {
        if l.layers.is_empty() {
            format!(
                "insert Looper {name} pressed: it starts, ends or cancels a recording, \
                 or plays one just made"
            )
        } else {
            format!(
                "insert Looper {name} pressed: it plays, records a layer or keeps the one \
                 being recorded"
            )
        }
    };
    let what = match id {
        "looper.loop_1" => pressed("Loop 1", one),
        "looper.loop_2" => pressed("Loop 2", two),
        "looper.stop" => "insert Looper stops both loops; a first recording under way is kept, \
                          a layer being added is dropped"
            .to_string(),
        "looper.clear" => {
            let n = crate::translate::looper::loop_of(id, args)? + 1;
            format!("insert Looper Loop {n} cleared")
        }
        _ => "insert Looper both loops cleared".to_string(),
    };
    let name = strip.map(|s| shown_name(&s.name)).unwrap_or_default();
    Ok(row(format!("Strip {name}"), what))
}

/// `Media "<name>"` for media item `media` of `doc`.
fn media_thing(doc: &Document, id: &str, media: u64) -> Result<String, VizError> {
    doc.media()
        .get(&MediaId(media))
        .map(|m| format!("Media \"{}\"", shown_name(&m.name)))
        .ok_or_else(|| model(format!("{id}: `media` names no media item")))
}

/// `Surface "<name>"`.
fn surface_thing(name: &str) -> String {
    format!("Surface \"{}\"", shown_name(name))
}

/// "48 kHz 24-bit".
fn format_words(f: AudioFormat) -> String {
    f.label().replace(", ", " ")
}

/// The format `rate` and `depth` make of `now`: a part not given stays.
fn project_format(
    id: &str,
    args: &[(String, ArgValue)],
    now: AudioFormat,
) -> Result<AudioFormat, VizError> {
    let (rate, depth) = (opt_text(id, args, "rate")?, opt_text(id, args, "depth")?);
    if rate.is_none() && depth.is_none() {
        return Err(model(format!("{id}: give `rate` or `depth`")));
    }
    let rate = match rate {
        None => now.sample_rate,
        Some(t) => t
            .parse::<u32>()
            .ok()
            .filter(|r| AudioFormat::RATES.contains(r))
            .ok_or_else(|| model(format!("{id}: `rate` is not a project rate")))?,
    };
    let depth = match depth {
        None => now.depth,
        Some("16") => BitDepth::Int16,
        Some("24") => BitDepth::Int24,
        Some("32f") => BitDepth::Float32,
        Some(_) => return Err(model(format!("{id}: `depth` is 16, 24 or 32f"))),
    };
    Ok(AudioFormat {
        sample_rate: rate,
        depth,
    })
}

/// Normalize's level as the app reads it: decimal text (a typographic
/// minus too), −96 to 0 dB.
fn peak_db(id: &str, args: &[(String, ArgValue)]) -> Result<f64, VizError> {
    let t = need_text(id, args, "peak_db")?;
    t.trim()
        .replace('\u{2212}', "-")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (-96.0..=0.0).contains(v))
        .ok_or_else(|| model(format!("{id}: `peak_db` must be from -96 to 0 dB")))
}

/// One row per audio region `events` names: `Region "Gtr"` / `normalized
/// to −1.0 dB`.
fn normalize(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<Vec<ChangeItemRow>, VizError> {
    let events = id_list(id, args, "events")?;
    let peak = peak_db(id, args)?;
    let level = if peak < 0.0 {
        format!("\u{2212}{:.1} dB", -peak)
    } else {
        "0.0 dB".to_string()
    };
    events
        .into_iter()
        .map(|e| {
            let (event, _) = doc
                .event(EventId(e))
                .map_err(|_| model(format!("{id}: `events`: {e} names no event")))?;
            if !matches!(event.body, EventBody::AudioRegion { .. }) {
                return Err(model(format!("{id}: `events`: {e} is not an audio region")));
            }
            Ok(row(
                format!("Region \"{}\"", region_name(doc, event)),
                format!("normalized to {level}"),
            ))
        })
        .collect()
}

/// The installed plug-in `text` (`clap:`, `au:` or `vst3:` and its id)
/// names: its name as the Plugin Manager lists it.
fn plugin_name(id: &str, text: &str) -> Result<String, VizError> {
    use core_model::mixer::PluginFormat;
    let (format, plugin) = text
        .split_once(':')
        .and_then(|(f, rest)| {
            let format = match f {
                "clap" => PluginFormat::Clap,
                "au" => PluginFormat::Au,
                "vst3" => PluginFormat::Vst3,
                _ => return None,
            };
            (!rest.is_empty()).then_some((format, rest))
        })
        .ok_or_else(|| {
            model(format!(
                "{id}: `plugin` must be clap:<id>, au:<id> or vst3:<id> of an installed plug-in"
            ))
        })?;
    crate::catalog::with(|c| {
        c.entries()
            .iter()
            .find(|e| e.plugin.format == format && e.plugin.id == plugin)
            .map(|e| shown_name(&e.plugin.name))
    })
    .ok_or_else(|| model(format!("{id}: `plugin` names no installed plug-in")))
}

/// What `surface.unlearn` forgets, in words: a command's menu title, or a
/// control of the song, checked against `doc`. Exactly one of `target`
/// and `command`.
fn unlearned(doc: &Document, id: &str, args: &[(String, ArgValue)]) -> Result<String, VizError> {
    use crate::events::AutomationTargetRow as T;
    let target = opt_text(id, args, "target")?;
    let command = opt_text(id, args, "command")?;
    match (target, command) {
        (None, Some(c)) => core_control::registry::find(c)
            .map(|spec| shown_name(spec.title))
            .ok_or_else(|| model(format!("{id}: `command` names no command"))),
        (Some(t), None) => {
            let bad = || model(format!("{id}: `target` names no control of the song"));
            let parsed =
                crate::automation::parse_automation_target(t.to_owned()).ok_or_else(bad)?;
            let strip = |s: u64| -> Result<String, VizError> {
                doc.mixer()
                    .strip(StripId(s))
                    .map(|x| shown_name(&x.name))
                    .map_err(|_| bad())
            };
            Ok(match parsed {
                T::StripFader { strip: s } => format!("{} fader", strip(s)?),
                T::StripPan { strip: s } => format!("{} pan", strip(s)?),
                T::StripMute { strip: s } => format!("{} mute", strip(s)?),
                T::StripSolo { strip: s } => format!("{} solo", strip(s)?),
                T::SendLevel { strip: s, send } => {
                    format!("{} send {}", strip(s)?, u32::from(send) + 1)
                }
                T::PluginParam { slot, param } => {
                    let p = doc.plugin_slot(PluginInstanceId(slot)).ok_or_else(bad)?;
                    format!("{} parameter {param}", shown_name(&p.plugin.name))
                }
                T::VelocityScale { .. } => "velocity scale".to_string(),
                T::VcaFader { vca } => {
                    let v = doc.mixer().vca(VcaId(vca)).map_err(|_| bad())?;
                    format!("{} fader", shown_name(&v.name))
                }
            })
        }
        _ => Err(model(format!(
            "{id}: give exactly one of `target` and `command`"
        ))),
    }
}

/// A tick of the layout's marks, within its limit.
fn mark(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<i64, VizError> {
    let t = need_int(id, args, name)?;
    if !(-TICK_LIMIT..=TICK_LIMIT).contains(&t) {
        return Err(model(format!("{id}: `{name}` is out of range")));
    }
    Ok(t)
}

/// A locator's number, 0 to 9.
fn locator(id: &str, args: &[(String, ArgValue)]) -> Result<u64, VizError> {
    opt_id(id, args, "index")?
        .filter(|n| *n <= 9)
        .ok_or_else(|| model(format!("{id}: `index` is a locator from 0 to 9")))
}

/// A tick as `bar.beat.unit`, 960 units to the beat, in the meter of the
/// sequence the transport counts in (`shown`, as the transport's fields
/// do), else the song's lowest-id sequence; 4/4 from bar 1 when it has
/// none.
fn position(doc: &Document, shown: Option<SeqId>, t: i64) -> String {
    let default = MeterMap::default();
    let meter = shown
        .and_then(|id| doc.sequence(id).ok())
        .or_else(|| {
            doc.sequences()
                .iter()
                .min_by_key(|(id, _)| **id)
                .map(|(_, s)| s)
        })
        .map_or(&default, |s| &s.meter);
    let p = meter.tick_to_bbu(Tick(t), 960);
    format!("{}.{}.{}", p.bar, p.beat, p.unit)
}
