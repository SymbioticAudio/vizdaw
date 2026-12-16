//! Print MIDI Effects (MIDI effects plan, Task 6): renders a playback-mode
//! lane's chain offline over a tick range into events, as playback would
//! send them. Control thread only; it allocates freely.

use crate::backend::MidiPortInfo;
use crate::input_fx::{At, Expr, InputChain, LiveMsg, up32};
use crate::schedule::{CompileOptions, TargetIdx, TempoTable, compile};
use core_model::command::{Command, LaneCmd, apply};
use core_model::document::{DestKind, Document};
use core_model::event::{EventBody, EventSpec, PerNoteCtl, PerNoteKind};
use core_model::ids::{LaneId, SeqId};
use core_model::lane::FxActsOn;
use core_model::time::Tick;

/// Why a lane cannot be printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintError {
    /// The lane's effects act on input, not on playback.
    NotPlayback,
    /// No such lane (or sequence) to print.
    NoLane,
}

impl std::fmt::Display for PrintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PrintError::NotPlayback => "the track's MIDI effects don't act on playback",
            PrintError::NoLane => "no such track",
        })
    }
}

impl std::error::Error for PrintError {}

/// Renders `lane`'s MIDI effects over `range` (ticks, end exclusive) into
/// events: notes with their length and velocities, and controllers, bend,
/// pressure and program changes as their own kinds, in time order.
///
/// Only the lane's events that start in the range feed a fresh chain, and
/// it is clocked exactly as playback clocks it (from the range start, on the
/// song grid), so the result is what playback sends there. Notes still
/// sounding at the range end end there. The lane's mute and solo, and
/// other lanes' solo, are ignored. Nothing in the range prints nothing.
pub fn print_midi_fx(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
    range: (Tick, Tick),
    sample_rate: f64,
) -> Result<Vec<EventSpec>, PrintError> {
    let s = doc.sequence(seq).map_err(|_| PrintError::NoLane)?;
    let l = s
        .lanes
        .iter()
        .find(|l| l.id == lane)
        .ok_or(PrintError::NoLane)?;
    if l.acts_on != FxActsOn::Playback {
        return Err(PrintError::NotPlayback);
    }
    // Every MIDI port the document names counts as present: Print does not
    // depend on what is plugged in.
    let mut opts = CompileOptions::new(sample_rate);
    for d in doc.instruments().values() {
        if let DestKind::MidiEndpoint { endpoint_ref, .. } = &d.kind
            && !opts.ports.iter().any(|p| &p.name == endpoint_ref)
        {
            opts.ports.push(MidiPortInfo {
                name: endpoint_ref.clone(),
                short: String::new(),
                unique_id: None,
            });
        }
    }
    // Print ignores mute and solo (playback does not): the source is
    // compiled unmuted and soloed, so no other lane's solo silences it.
    let audible = apply(
        doc,
        &Command::Lane(LaneCmd::SetFlags {
            seq,
            lane,
            mute: Some(false),
            solo: Some(true),
            arm: None,
        }),
    )
    .map_err(|_| PrintError::NoLane)?
    .doc;
    let (schedule, _) = compile(&audible, seq, &opts, &mut |_| Ok(Ok(TargetIdx(0))))
        .map_err(|_| PrintError::NoLane)?;
    let Some(fx) = schedule.fx_lanes.iter().find(|f| f.lane == lane) else {
        return Ok(Vec::new());
    };
    let tempo = &schedule.tempo;
    let from = tempo.tick_to_frame(range.0);
    let to = tempo.tick_to_frame(range.1);
    if to <= from {
        return Ok(Vec::new());
    }

    // Notes that start in the range, their ends, and whatever else falls
    // in it. Ends past the range never reach the chain: it is cut there.
    let mut open = [0u32; 128];
    let events: Vec<(u64, LiveMsg)> = fx
        .events
        .iter()
        .copied()
        .filter(|&(f, m)| {
            let inside = (from..to).contains(&f);
            match m {
                LiveMsg::NoteOn { pitch, .. } if inside => {
                    if let Some(c) = open.get_mut(usize::from(pitch & 0x7F)) {
                        *c += 1;
                    }
                    true
                }
                LiveMsg::NoteOff { pitch, .. } if inside => {
                    open.get_mut(usize::from(pitch & 0x7F)).is_some_and(|c| {
                        let ours = *c > 0;
                        *c = c.saturating_sub(1);
                        ours
                    })
                }
                _ => inside,
            }
        })
        .collect();

    let fx_config: Vec<_> = l.input_fx.iter().cloned().collect();
    let mut chain = InputChain::new(&fx_config);
    let mut out: Vec<(u64, LiveMsg)> = Vec::new();
    let mut cursor = 0;
    chain.play(
        &events,
        &mut cursor,
        tempo,
        sample_rate,
        (from, to),
        &mut |base, at, m| out.push((base + u64::from(at.block), m)),
    );
    chain.flush(At::NOW, &mut |_, m| out.push((to, m)));
    Ok(to_specs(&out, tempo, to))
}

/// Pairs the chain's output into notes and maps everything else to its
/// event kind. Notes left open end at `end`.
fn to_specs(out: &[(u64, LiveMsg)], tempo: &TempoTable, end: u64) -> Vec<EventSpec> {
    let tick = |f: u64| tempo.frame_to_tick(f);
    let mut specs: Vec<EventSpec> = Vec::new();
    // Per pitch, the indices of its sounding notes in `specs`, oldest first.
    let mut sounding: Vec<Vec<usize>> = vec![Vec::new(); 128];
    let close = |e: &mut EventSpec, at: Tick, release: u16| {
        if let EventBody::Note {
            duration,
            release_velocity,
            ..
        } = &mut e.body
        {
            *duration = Tick((at.0 - e.tick.0).max(0));
            *release_velocity = release;
        }
    };
    for &(f, m) in out {
        let t = tick(f);
        match m {
            LiveMsg::NoteOn {
                pitch,
                velocity,
                expr,
            } => {
                let mut per_note = Vec::new();
                if expr.bend != crate::input_fx::CENTER {
                    per_note.push(PerNoteCtl {
                        kind: PerNoteKind::PitchBend,
                        offset: Tick::ZERO,
                        value: expr.bend,
                    });
                }
                if expr.timbre != crate::input_fx::CENTER {
                    per_note.push(PerNoteCtl {
                        kind: PerNoteKind::Registered(74),
                        offset: Tick::ZERO,
                        value: expr.timbre,
                    });
                }
                if let Some(v) = sounding.get_mut(usize::from(pitch & 0x7F)) {
                    v.push(specs.len());
                }
                specs.push(EventSpec::new(
                    t,
                    EventBody::Note {
                        pitch: pitch & 0x7F,
                        velocity,
                        release_velocity: 0,
                        duration: Tick::ZERO,
                        attribute: None,
                        per_note: per_note.into_iter().collect(),
                    },
                ));
                if expr.pressure != 0 {
                    specs.push(EventSpec::new(
                        t,
                        EventBody::PolyPressure {
                            pitch: pitch & 0x7F,
                            value: expr.pressure,
                        },
                    ));
                }
            }
            LiveMsg::NoteOff { pitch, velocity } => {
                let Some(v) = sounding.get_mut(usize::from(pitch & 0x7F)) else {
                    continue;
                };
                if v.is_empty() {
                    continue;
                }
                let i = v.remove(0);
                if let Some(e) = specs.get_mut(i) {
                    close(e, t, velocity);
                }
            }
            LiveMsg::PerNote { pitch, expr, value } => {
                let note = sounding
                    .get(usize::from(pitch & 0x7F))
                    .and_then(|v| v.last().copied());
                let kind = match expr {
                    Expr::Pressure => {
                        specs.push(EventSpec::new(
                            t,
                            EventBody::PolyPressure {
                                pitch: pitch & 0x7F,
                                value,
                            },
                        ));
                        continue;
                    }
                    Expr::Bend => PerNoteKind::PitchBend,
                    Expr::Timbre => PerNoteKind::Registered(74),
                };
                if let Some(EventSpec {
                    tick: start,
                    body: EventBody::Note { per_note, .. },
                    ..
                }) = note.and_then(|i| specs.get_mut(i))
                {
                    per_note.push_back(PerNoteCtl {
                        kind,
                        offset: Tick(t.0 - start.0),
                        value,
                    });
                }
            }
            LiveMsg::Channel(msg) => {
                let [s, d1, d2] = msg.bytes;
                let (d1, d2) = (d1 & 0x7F, d2 & 0x7F);
                let body = match s & 0xF0 {
                    0xA0 => EventBody::PolyPressure {
                        pitch: d1,
                        value: up32(u32::from(d2), 7),
                    },
                    0xB0 => EventBody::Cc {
                        index: d1,
                        value: up32(u32::from(d2), 7),
                    },
                    0xC0 => EventBody::Program {
                        program: d1,
                        bank: None,
                    },
                    0xD0 => EventBody::ChannelPressure {
                        value: up32(u32::from(d1), 7),
                    },
                    0xE0 => EventBody::PitchBend {
                        value: up32(u32::from(d1) | (u32::from(d2) << 7), 14),
                    },
                    _ => continue,
                };
                specs.push(EventSpec::new(t, body));
            }
        }
    }
    // The chain's flush ends what it sounds; anything still open ends at
    // the range end too.
    let end = tick(end);
    for i in sounding.into_iter().flatten() {
        if let Some(e) = specs.get_mut(i) {
            close(e, end, 0);
        }
    }
    specs.sort_by_key(|e| e.tick);
    specs
}
