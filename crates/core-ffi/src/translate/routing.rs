//! The lane inputs and the destinations of the gap slice (Task 13:
//! cluster A, H10): what a track records and hears, its MIDI input
//! effects and MPE decoding, Track Synth, and a MIDI destination's return
//! latency, mix, MPE output, name, port and channel, or a new one. Each
//! checks its targets against the song, so a hostile argument is a
//! `Model` error naming it, never a panic.

use super::args::{model, need_id, need_text, opt_flag, opt_id, opt_int, opt_text, track};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use crate::tracks::TrackKindRow;
use core_control::registry::{ArgValue, NULL_TEXT};
use core_model::command::{Command, LaneCmd, RoutingCmd};
use core_model::document::{DestKind, Document, MAX_RETURN_LATENCY_MS, MidiMix};
use core_model::ids::DestId;
use core_model::lane::{FxActsOn, InputChannels, LaneInput, MonitorMode};
use core_model::mpe::{DEFAULT_BEND_RANGE, MAX_BEND_RANGE, MAX_MEMBERS, MpeConfig, MpeZone};

/// The refusal of Track Synth on an audio track or a track that plays no
/// external MIDI destination.
pub const NO_SYNTH: &str = "`lane` is not a MIDI track that plays an external MIDI destination";

fn given(args: &[(String, ArgValue)], name: &str) -> bool {
    args.iter().any(|(n, _)| n == name)
}

/// A flag argument that is false when absent.
fn flag_or_false(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<bool, VizError> {
    Ok(opt_flag(id, args, name)?.unwrap_or(false))
}

/// `lane.set_input`: what the track records, as the registry's `kind` and
/// its own parameters say (a parameter of another kind is refused).
pub(crate) fn set_input(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let audio_only = ["channel", "stereo", "return_of"];
    let midi_only = ["port", "midi_channel"];
    let refuse_given = |names: &[&str], kind: &str| match names.iter().find(|n| given(args, n)) {
        Some(n) => Err(model(format!("{id}: `{n}` does not go with kind {kind}"))),
        None => Ok(()),
    };
    let input = match need_text(id, args, "kind")? {
        "none" => {
            refuse_given(&audio_only, "none")?;
            refuse_given(&midi_only, "none")?;
            None
        }
        "audio" => {
            refuse_given(&midi_only, "audio")?;
            let channel = opt_int(id, args, "channel")?.unwrap_or(1);
            if !(1..=256).contains(&channel) {
                return Err(model(format!("{id}: `channel` must be from 1 to 256")));
            }
            let first = u16::try_from(channel - 1)
                .map_err(|_| model(format!("{id}: `channel` must be from 1 to 256")))?;
            let channels = if flag_or_false(id, args, "stereo")? {
                InputChannels::Stereo(first)
            } else {
                InputChannels::Mono(first)
            };
            let return_of = opt_id(id, args, "return_of")?.map(DestId);
            if let Some(d) = return_of {
                external(doc, id, "return_of", d)?;
            }
            Some(LaneInput::Audio {
                channels,
                return_of,
            })
        }
        "midi" => {
            refuse_given(&audio_only, "midi")?;
            let channel = match opt_int(id, args, "midi_channel")? {
                None => None,
                Some(c) if (1..=16).contains(&c) => u8::try_from(c - 1).ok(),
                Some(_) => {
                    return Err(model(format!("{id}: `midi_channel` must be from 1 to 16")));
                }
            };
            let port = opt_text(id, args, "port")?.map(str::to_owned);
            Some(LaneInput::Midi { port, channel })
        }
        _ => {
            return Err(model(format!("{id}: `kind` must be none, audio or midi")));
        }
    };
    if let Some(i) = &input {
        i.check()
            .map_err(|e| model(format!("{id}: `kind` takes no such input ({e})")))?;
    }
    Ok(vec![Command::Lane(LaneCmd::SetInput { seq, lane, input })])
}

/// `lane.set_monitor`: auto, input or off.
pub(crate) fn set_monitor(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let monitor = match need_text(id, args, "mode")? {
        "auto" => MonitorMode::Auto,
        "input" => MonitorMode::Input,
        "off" => MonitorMode::Off,
        _ => return Err(model(format!("{id}: `mode` must be auto, input or off"))),
    };
    Ok(vec![Command::Lane(LaneCmd::SetMonitor {
        seq,
        lane,
        monitor,
    })])
}

/// `lane.set_input_fx`: the whole chain, as JSON; `[]` clears it.
pub(crate) fn set_input_fx(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let rows = crate::input_fx::input_fx_from_json(need_text(id, args, "chain")?.to_owned())
        .map_err(|e| model(format!("{id}: `chain`: {}", e)))?;
    let chain: Vec<core_model::input_fx::InputFx> = rows.iter().map(Into::into).collect();
    core_model::input_fx::check_chain(&chain).map_err(|e| model(format!("{id}: `chain`: {e}")))?;
    Ok(vec![Command::Lane(LaneCmd::SetInputFx {
        seq,
        lane,
        chain,
    })])
}

/// `lane.set_fx_acts_on`: whether the chain acts on live input or on the
/// notes the lane plays back.
pub(crate) fn set_fx_acts_on(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let acts_on = match need_text(id, args, "acts_on")? {
        "input" => FxActsOn::Input,
        "playback" => FxActsOn::Playback,
        _ => return Err(model(format!("{id}: `acts_on` must be input or playback"))),
    };
    Ok(vec![Command::Lane(LaneCmd::SetFxActsOn {
        seq,
        lane,
        acts_on,
    })])
}

/// The MPE setting the args ask for (`zone`, `members`, `bend_range`):
/// `None` for off, which takes neither of the others.
fn mpe_of(id: &str, args: &[(String, ArgValue)]) -> Result<Option<MpeConfig>, VizError> {
    let zone = match need_text(id, args, "zone")? {
        "off" => {
            for n in ["members", "bend_range"] {
                if given(args, n) {
                    return Err(model(format!("{id}: `{n}` does not go with zone off")));
                }
            }
            return Ok(None);
        }
        "lower" => MpeZone::Lower,
        "upper" => MpeZone::Upper,
        _ => {
            return Err(model(format!("{id}: `zone` must be off, lower or upper")));
        }
    };
    let ranged = |name: &str, max: u8, default: u8| -> Result<u8, VizError> {
        match opt_int(id, args, name)? {
            None => Ok(default),
            Some(v) if (1..=i64::from(max)).contains(&v) => {
                u8::try_from(v).map_err(|_| model(format!("{id}: `{name}` is out of range")))
            }
            Some(_) => Err(model(format!("{id}: `{name}` must be from 1 to {max}"))),
        }
    };
    Ok(Some(MpeConfig {
        zone,
        members: ranged("members", MAX_MEMBERS, MAX_MEMBERS)?,
        bend_range: ranged("bend_range", MAX_BEND_RANGE, DEFAULT_BEND_RANGE)?,
    }))
}

/// `lane.set_mpe`: the track's MPE input decoding.
pub(crate) fn set_lane_mpe(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let mpe = mpe_of(id, args)?;
    Ok(vec![Command::Lane(LaneCmd::SetMpe { seq, lane, mpe })])
}

/// `lane.track_synth`: set up the audio track that records the external
/// synth a MIDI track plays. `mute_after` is bookkeeping of the real run
/// (what the next recording mutes): it changes nothing in the song, so
/// the preview takes it as read.
pub(crate) fn track_synth(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let plays_external = doc
        .lane(seq, lane)?
        .midi_dest
        .and_then(|d| doc.instruments().get(&d))
        .is_some_and(|d| d.kind.is_external());
    if crate::tracks::track_kind(doc, seq, lane)? == TrackKindRow::Audio || !plays_external {
        return Err(model(format!("{id}: {NO_SYNTH}")));
    }
    let channel = opt_int(id, args, "channel")?.unwrap_or(1);
    if !(1..=256).contains(&channel) {
        return Err(model(format!("{id}: `channel` must be from 1 to 256")));
    }
    let first = u16::try_from(channel - 1)
        .map_err(|_| model(format!("{id}: `channel` must be from 1 to 256")))?;
    let channels = if flag_or_false(id, args, "stereo")? {
        InputChannels::Stereo(first)
    } else {
        InputChannels::Mono(first)
    };
    LaneInput::Audio {
        channels,
        return_of: None,
    }
    .check()
    .map_err(|e| model(format!("{id}: `channel` is out of range ({e})")))?;
    let arm_midi = flag_or_false(id, args, "arm_midi")?;
    flag_or_false(id, args, "mute_after")?;
    Ok(vec![Command::Lane(LaneCmd::TrackSynth {
        seq,
        lane,
        channels,
        arm_midi,
    })])
}

/// The destination `dest` the args name, which the song has.
fn destination(doc: &Document, id: &str, args: &[(String, ArgValue)]) -> Result<DestId, VizError> {
    let dest = DestId(need_id(id, args, "dest")?);
    if !doc.instruments().contains_key(&dest) {
        return Err(model(format!("{id}: `dest` names no destination")));
    }
    Ok(dest)
}

/// `dest` (named by parameter `param`) must be an external MIDI
/// destination.
fn external(doc: &Document, id: &str, param: &str, dest: DestId) -> Result<(), VizError> {
    match doc.instruments().get(&dest) {
        Some(d) if d.kind.is_external() => Ok(()),
        Some(_) => Err(model(format!(
            "{id}: `{param}` is not an external MIDI destination"
        ))),
        None => Err(model(format!("{id}: `{param}` names no destination"))),
    }
}

/// `destination.set_return_latency`: milliseconds, 0 to 500, as plain
/// text ("12.5").
pub(crate) fn set_return_latency(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let dest = destination(doc, id, args)?;
    external(doc, id, "dest", dest)?;
    let text = need_text(id, args, "ms")?.trim();
    let plain = !text.is_empty()
        && text.chars().count() <= 16
        && text.chars().all(|c| c.is_ascii_digit() || c == '.');
    let ms = plain
        .then(|| text.parse::<f32>().ok())
        .flatten()
        .filter(|v| v.is_finite() && (0.0..=MAX_RETURN_LATENCY_MS).contains(v))
        .ok_or_else(|| {
            model(format!(
                "{id}: `ms` must be a plain number from 0 to {MAX_RETURN_LATENCY_MS}, such as \"12.5\""
            ))
        })?;
    Ok(vec![Command::Routing(RoutingCmd::SetReturnLatency {
        dest,
        ms,
    })])
}

/// A MIDI controller of the mix: absent keeps it, null sets none, else
/// 0 to 127.
fn controller(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
    old: Option<u8>,
) -> Result<Option<u8>, VizError> {
    match args.iter().find(|(n, _)| n == name).map(|(_, v)| v) {
        None => Ok(old),
        Some(ArgValue::Text(t)) if t == NULL_TEXT => Ok(None),
        Some(ArgValue::Int(v)) if (0..=127).contains(v) => Ok(u8::try_from(*v).ok()),
        Some(_) => Err(model(format!(
            "{id}: `{name}` must be from 0 to 127, or null"
        ))),
    }
}

/// `destination.set_midi_mix`: volume, pan and mute of an external
/// destination; an absent one keeps what is set, and at least one is
/// given.
pub(crate) fn set_midi_mix(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let dest = destination(doc, id, args)?;
    external(doc, id, "dest", dest)?;
    if !["volume", "pan", "mute"].iter().any(|n| given(args, n)) {
        return Err(model(format!(
            "{id}: give at least one of `volume`, `pan` and `mute`"
        )));
    }
    let old = doc
        .instruments()
        .get(&dest)
        .map_or_else(MidiMix::default, |d| d.midi_mix);
    let mix = MidiMix {
        volume: controller(id, args, "volume", old.volume)?,
        pan: controller(id, args, "pan", old.pan)?,
        mute: opt_flag(id, args, "mute")?.unwrap_or(old.mute),
    };
    Ok(vec![Command::Routing(RoutingCmd::SetMidiMix { dest, mix })])
}

/// `destination.set_mpe`: a destination's MPE output.
pub(crate) fn set_destination_mpe(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let dest = destination(doc, id, args)?;
    let mpe = mpe_of(id, args)?;
    Ok(vec![Command::Routing(RoutingCmd::SetMpe { dest, mpe })])
}

/// A destination's name, port and channel, as the editor and New MIDI
/// Destination take them: the name trimmed, the channel 1 to 16 as the
/// model's 0 to 15.
fn midi_fields(
    id: &str,
    args: &[(String, ArgValue)],
    channel_default: Option<i64>,
) -> Result<(String, String, u8), VizError> {
    let name = need_text(id, args, "name")?.trim().to_owned();
    let port = need_text(id, args, "port")?.to_owned();
    let channel = opt_int(id, args, "channel")?
        .or(channel_default)
        .ok_or_else(|| model(format!("{id}: give `channel`")))?;
    if !(1..=16).contains(&channel) {
        return Err(model(format!("{id}: `channel` must be from 1 to 16")));
    }
    let channel = u8::try_from(channel - 1)
        .map_err(|_| model(format!("{id}: `channel` must be from 1 to 16")))?;
    crate::session::check_midi_fields(&name, &port, channel)
        .map_err(|e| model(format!("{id}: {}", e)))?;
    Ok((name, port, channel))
}

/// `destination.add_midi`: a new external MIDI destination.
pub(crate) fn add_midi(
    _doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (name, port, channel) = midi_fields(id, args, Some(1))?;
    crate::session::check_new_port(&port).map_err(|e| model(format!("{id}: `port`: {}", e)))?;
    Ok(vec![Command::Routing(RoutingCmd::AddDestination {
        name,
        kind: DestKind::MidiEndpoint {
            endpoint_ref: port,
            group: 0,
            channel,
        },
        default_patch: None,
    })])
}

/// `destination.edit_midi`: an external destination's name, port and
/// channel, as the destination editor does: a name, then a port or
/// channel change, in one step; nothing changed is nothing to do.
pub(crate) fn edit_midi(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let dest = destination(doc, id, args)?;
    let (name, port, channel) = midi_fields(id, args, None)?;
    external(doc, id, "dest", dest)?;
    let Some(old) = doc.instruments().get(&dest) else {
        return Err(model(format!("{id}: `dest` names no destination")));
    };
    let DestKind::MidiEndpoint {
        endpoint_ref,
        group,
        channel: old_channel,
    } = &old.kind
    else {
        return Err(model(format!(
            "{id}: `dest` is not an external MIDI destination"
        )));
    };
    if port != *endpoint_ref {
        crate::session::check_new_port(&port).map_err(|e| model(format!("{id}: `port`: {}", e)))?;
    }
    let mut cmds = Vec::new();
    if name != old.name {
        cmds.push(Command::Routing(RoutingCmd::RenameDestination {
            dest,
            name,
        }));
    }
    if port != *endpoint_ref || channel != *old_channel {
        cmds.push(Command::Routing(RoutingCmd::EditDestination {
            dest,
            kind: DestKind::MidiEndpoint {
                endpoint_ref: port,
                group: *group,
                channel,
            },
            default_patch: old.default_patch,
        }));
    }
    Ok(cmds)
}
