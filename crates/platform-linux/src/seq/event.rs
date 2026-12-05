//! Sequencer events and MIDI bytes, port names and which ports are listed.
//!
//! The kinds are `snd_seq_event_type`'s. A note-on, note-off and key
//! pressure carry their note in `param` and velocity or pressure in
//! `value` (`snd_seq_ev_note_t`); every other short kind fills
//! `snd_seq_ev_ctrl_t`, its value in `value`.

use crate::seq::api::{Addr, SeqPort};
use core_engine::backend::MidiPortInfo;

/// `snd_seq_event_type`'s kinds that are MIDI.
pub mod kind {
    /// A note-on.
    pub const NOTEON: u8 = 6;
    /// A note-off.
    pub const NOTEOFF: u8 = 7;
    /// Key pressure.
    pub const KEYPRESS: u8 = 8;
    /// A controller.
    pub const CONTROLLER: u8 = 10;
    /// A programme change.
    pub const PGMCHANGE: u8 = 11;
    /// Channel pressure.
    pub const CHANPRESS: u8 = 12;
    /// Pitch bend, −8192…8191.
    pub const PITCHBEND: u8 = 13;
    /// A 14-bit controller.
    pub const CONTROL14: u8 = 14;
    /// An NRPN.
    pub const NONREGPARAM: u8 = 15;
    /// An RPN.
    pub const REGPARAM: u8 = 16;
    /// Song position, in sixteenths.
    pub const SONGPOS: u8 = 20;
    /// Song select.
    pub const SONGSEL: u8 = 21;
    /// A time code quarter frame.
    pub const QFRAME: u8 = 22;
    /// Start.
    pub const START: u8 = 30;
    /// Continue.
    pub const CONTINUE: u8 = 31;
    /// Stop.
    pub const STOP: u8 = 32;
    /// Clock.
    pub const CLOCK: u8 = 36;
    /// Tune request.
    pub const TUNE_REQUEST: u8 = 40;
    /// Reset.
    pub const RESET: u8 = 41;
    /// Active sensing.
    pub const SENSING: u8 = 42;
    /// A SysEx, or a piece of one (a variable event).
    pub const SYSEX: u8 = 130;
}

/// Whether events of `kind` carry `snd_seq_ev_note_t` (else
/// `snd_seq_ev_ctrl_t`).
pub fn is_note(kind: u8) -> bool {
    matches!(kind, kind::NOTEON | kind::NOTEOFF | kind::KEYPRESS)
}

/// An event VizDAW sends: one MIDI message of the kinds in [`kind`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeqEvent {
    /// Any kind but SysEx.
    Short {
        /// Its kind.
        kind: u8,
        /// Its channel, 0–15.
        channel: u8,
        /// The note, controller or parameter.
        param: u32,
        /// The velocity, pressure or value.
        value: i32,
    },
    /// A SysEx, or a piece of one: its bytes as they go on the wire.
    Sysex(Vec<u8>),
}

/// What an event read from the sequencer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body<'a> {
    /// A fixed-length event, as [`SeqEvent::Short`].
    Short {
        /// Its kind.
        kind: u8,
        /// Its channel.
        channel: u8,
        /// The note, controller or parameter.
        param: u32,
        /// The velocity, pressure or value.
        value: i32,
    },
    /// A SysEx event: a piece of a message, in the library's buffer.
    Sysex(&'a [u8]),
}

/// An event as `snd_seq_event_input` gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEvent<'a> {
    /// The port that sent it.
    pub source: Addr,
    /// Its real time on the client's queue, ns (`None`: it is not stamped
    /// in real time).
    pub time_ns: Option<u64>,
    /// What it holds.
    pub body: Body<'a>,
}

/// The MIDI bytes of `e` in `out`; how many (0: it is no MIDI message, or
/// a SysEx). A 14-bit controller, an RPN and an NRPN are their two or four
/// controllers. No allocation.
pub fn to_bytes(e: &RawEvent<'_>, out: &mut [u8; 12]) -> usize {
    let Body::Short {
        kind,
        channel,
        param,
        value,
    } = e.body
    else {
        return 0;
    };
    let ch = channel & 0x0F;
    let seven = |v: i32| (v & 0x7F) as u8;
    let p = seven(param as i32);
    let mut n = 0;
    let mut put = |bytes: &[u8]| {
        for b in bytes {
            if let Some(slot) = out.get_mut(n) {
                *slot = *b;
                n += 1;
            }
        }
    };
    let cc = |c: u8, v: u8| [0xB0 | ch, c, v];
    match kind {
        kind::NOTEON => put(&[0x90 | ch, p, seven(value)]),
        kind::NOTEOFF => put(&[0x80 | ch, p, seven(value)]),
        kind::KEYPRESS => put(&[0xA0 | ch, p, seven(value)]),
        kind::CONTROLLER => put(&cc(p, seven(value))),
        kind::PGMCHANGE => put(&[0xC0 | ch, seven(value)]),
        kind::CHANPRESS => put(&[0xD0 | ch, seven(value)]),
        kind::PITCHBEND => {
            let v = value.clamp(-8192, 8191) + 8192;
            put(&[0xE0 | ch, seven(v), seven(v >> 7)]);
        }
        // As the kernel's own decoder: a controller under 32 is its MSB
        // and the LSB at 32 more; the others have seven bits.
        kind::CONTROL14 if param < 32 => {
            put(&cc(p, seven(value >> 7)));
            put(&cc(p + 32, seven(value)));
        }
        kind::CONTROL14 if param < 128 => put(&cc(p, seven(value))),
        kind::NONREGPARAM | kind::REGPARAM => {
            let (msb, lsb) = if kind == kind::NONREGPARAM {
                (99, 98)
            } else {
                (101, 100)
            };
            put(&cc(msb, seven(param as i32 >> 7)));
            put(&cc(lsb, p));
            put(&cc(6, seven(value >> 7)));
            put(&cc(38, seven(value)));
        }
        kind::QFRAME => put(&[0xF1, seven(value)]),
        kind::SONGPOS => put(&[0xF2, seven(value), seven(value >> 7)]),
        kind::SONGSEL => put(&[0xF3, seven(value)]),
        kind::TUNE_REQUEST => put(&[0xF6]),
        kind::CLOCK => put(&[0xF8]),
        kind::START => put(&[0xFA]),
        kind::CONTINUE => put(&[0xFB]),
        kind::STOP => put(&[0xFC]),
        kind::SENSING => put(&[0xFE]),
        kind::RESET => put(&[0xFF]),
        _ => {}
    }
    n
}

/// The event of one MIDI message (`None`: it is none, or too short). A
/// SysEx is taken as it is, F0 to F7.
pub fn from_bytes(msg: &[u8]) -> Option<SeqEvent> {
    let (&status, data) = msg.split_first()?;
    let d = |i: usize| data.get(i).map(|b| b & 0x7F);
    let short = |kind: u8, param: u8, value: i32| SeqEvent::Short {
        kind,
        channel: if status < 0xF0 { status & 0x0F } else { 0 },
        param: u32::from(param),
        value,
    };
    let two = || Some((d(0)?, d(1)?));
    Some(match status {
        0x80..=0xEF => match status & 0xF0 {
            0x80 => two().map(|(a, b)| short(kind::NOTEOFF, a, b.into()))?,
            0x90 => two().map(|(a, b)| short(kind::NOTEON, a, b.into()))?,
            0xA0 => two().map(|(a, b)| short(kind::KEYPRESS, a, b.into()))?,
            0xB0 => two().map(|(a, b)| short(kind::CONTROLLER, a, b.into()))?,
            0xC0 => short(kind::PGMCHANGE, 0, d(0)?.into()),
            0xD0 => short(kind::CHANPRESS, 0, d(0)?.into()),
            _ => two().map(|(a, b)| {
                short(
                    kind::PITCHBEND,
                    0,
                    (i32::from(b) << 7 | i32::from(a)) - 8192,
                )
            })?,
        },
        0xF0 if msg.last() == Some(&0xF7) && msg.len() >= 2 => SeqEvent::Sysex(msg.to_vec()),
        0xF1 => short(kind::QFRAME, 0, d(0)?.into()),
        0xF2 => two().map(|(a, b)| short(kind::SONGPOS, 0, i32::from(b) << 7 | i32::from(a)))?,
        0xF3 => short(kind::SONGSEL, 0, d(0)?.into()),
        0xF6 => short(kind::TUNE_REQUEST, 0, 0),
        0xF8 => short(kind::CLOCK, 0, 0),
        0xFA => short(kind::START, 0, 0),
        0xFB => short(kind::CONTINUE, 0, 0),
        0xFC => short(kind::STOP, 0, 0),
        0xFE => short(kind::SENSING, 0, 0),
        0xFF => short(kind::RESET, 0, 0),
        _ => return None,
    })
}

/// When an event stamped `event_queue_ns` was played, in host time:
/// `now_ns` less how long ago the queue stamped it, both clocks read once
/// per wake-up. Never later than now, never 0 (0 is "now" to the engine).
pub fn event_host_ns(now_ns: u64, queue_now_ns: u64, event_queue_ns: u64) -> u64 {
    now_ns
        .saturating_sub(queue_now_ns.saturating_sub(event_queue_ns))
        .max(1)
}

/// The port's full name: its own when that begins with its client's
/// ("Keyboard MIDI 1"), else the two ("Synth Port 0").
pub fn full_name(p: &SeqPort) -> String {
    let (client, port) = (p.client_name.trim(), p.port_name.trim());
    if port.starts_with(client) {
        port.to_string()
    } else {
        format!("{client} {port}").trim().to_string()
    }
}

/// The port as the app lists it: by its full name; no short name (no Linux
/// build saved one); its address as its unique ID.
pub fn port_info(p: &SeqPort) -> MidiPortInfo {
    MidiPortInfo {
        name: full_name(p),
        short: String::new(),
        unique_id: Some(p.client * 256 + p.port),
    }
}

/// Whether the app lists `p` as a source (`as_source`) or a destination:
/// exported, with the capability, and neither the system's (client 0),
/// nor of VizDAW's own clients `own`, nor a PipeWire bridge's (whose ports
/// repeat the hardware's).
pub fn listed(p: &SeqPort, own: &[i32], as_source: bool) -> bool {
    let able = if as_source { p.source } else { p.destination };
    able && !p.no_export
        && p.client != 0
        && !own.contains(&p.client)
        && !p.client_name.starts_with("PipeWire-")
}

/// The sources the app lists, in the sequencer's order (one without a
/// name too).
pub fn sources(ports: &[SeqPort], own: &[i32]) -> Vec<(Addr, MidiPortInfo)> {
    ports
        .iter()
        .filter(|p| listed(p, own, true))
        .map(|p| (p.addr(), port_info(p)))
        .collect()
}

/// The destinations the app lists, in the sequencer's order, those with a
/// name.
pub fn destinations(ports: &[SeqPort], own: &[i32]) -> Vec<(Addr, MidiPortInfo)> {
    ports
        .iter()
        .filter(|p| listed(p, own, false))
        .map(|p| (p.addr(), port_info(p)))
        .filter(|(_, info)| !info.name.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seq::api::SeqPort;

    fn raw(e: &SeqEvent) -> RawEvent<'_> {
        let body = match e {
            SeqEvent::Short {
                kind,
                channel,
                param,
                value,
            } => Body::Short {
                kind: *kind,
                channel: *channel,
                param: *param,
                value: *value,
            },
            SeqEvent::Sysex(b) => Body::Sysex(b),
        };
        RawEvent {
            source: (20, 0),
            time_ns: None,
            body,
        }
    }

    fn bytes_of(e: &SeqEvent) -> Vec<u8> {
        let mut out = [0u8; 12];
        let n = to_bytes(&raw(e), &mut out);
        out[..n].to_vec()
    }

    fn short(kind: u8, channel: u8, param: u32, value: i32) -> SeqEvent {
        SeqEvent::Short {
            kind,
            channel,
            param,
            value,
        }
    }

    #[test]
    fn messages_survive_the_round_trip() {
        let messages: &[&[u8]] = &[
            &[0x93, 60, 100],
            &[0x90, 60, 0],
            &[0x85, 61, 64],
            &[0xA2, 62, 30],
            &[0xB1, 7, 99],
            &[0xB0, 99, 1],
            &[0xB0, 6, 5],
            &[0xCF, 12],
            &[0xD4, 77],
            &[0xE0, 0, 0],
            &[0xE0, 0, 64],
            &[0xEF, 127, 127],
            &[0xF1, 0x35],
            &[0xF2, 0x10, 0x20],
            &[0xF3, 5],
            &[0xF6],
            &[0xF8],
            &[0xFA],
            &[0xFB],
            &[0xFC],
            &[0xFE],
            &[0xFF],
            &[0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7],
        ];
        for m in messages {
            let e = from_bytes(m).unwrap_or_else(|| panic!("{m:x?}"));
            if let SeqEvent::Sysex(b) = &e {
                assert_eq!(b.as_slice(), *m);
                assert_eq!(bytes_of(&e), [0u8; 0], "SysEx is gathered elsewhere");
                continue;
            }
            assert_eq!(bytes_of(&e), *m, "{e:?}");
        }
        // The kinds and values the sequencer has for them.
        assert_eq!(from_bytes(&[0x93, 60, 100]), Some(short(6, 3, 60, 100)));
        assert_eq!(from_bytes(&[0x85, 61, 64]), Some(short(7, 5, 61, 64)));
        assert_eq!(from_bytes(&[0xB1, 7, 99]), Some(short(10, 1, 7, 99)));
        assert_eq!(from_bytes(&[0xE0, 0, 0]), Some(short(13, 0, 0, -8192)));
        assert_eq!(from_bytes(&[0xE0, 0, 64]), Some(short(13, 0, 0, 0)));
        assert_eq!(from_bytes(&[0xEF, 127, 127]), Some(short(13, 15, 0, 8191)));
        assert_eq!(
            from_bytes(&[0xF2, 0x10, 0x20]),
            Some(short(20, 0, 0, 0x1010))
        );
        // Bend 0, 8192 and 16383 on the wire; a bend out of range is held
        // at its end.
        assert_eq!(bytes_of(&short(13, 2, 0, -8192)), [0xE2, 0, 0]);
        assert_eq!(bytes_of(&short(13, 2, 0, 0)), [0xE2, 0, 64]);
        assert_eq!(bytes_of(&short(13, 2, 0, 8191)), [0xE2, 127, 127]);
        assert_eq!(bytes_of(&short(13, 2, 0, 9000)), [0xE2, 127, 127]);
        // 14-bit controllers, NRPN and RPN go as their controllers.
        assert_eq!(
            bytes_of(&short(14, 1, 7, 0x1234)),
            [0xB1, 7, 0x24, 0xB1, 39, 0x34]
        );
        assert_eq!(bytes_of(&short(14, 1, 70, 0x45)), [0xB1, 70, 0x45]);
        assert_eq!(
            bytes_of(&short(15, 0, 0x0102, 0x0304)),
            [0xB0, 99, 2, 0xB0, 98, 2, 0xB0, 6, 6, 0xB0, 38, 4]
        );
        assert_eq!(
            bytes_of(&short(16, 9, 0, 0x0100)),
            [0xB9, 101, 0, 0xB9, 100, 0, 0xB9, 6, 2, 0xB9, 38, 0]
        );
        // What is not a MIDI message has no bytes; bytes that are none no
        // event.
        assert_eq!(bytes_of(&short(5, 0, 60, 100)), [0u8; 0], "a timed note");
        assert_eq!(bytes_of(&short(66, 0, 0, 0)), [0u8; 0], "a port event");
        for m in [&[][..], &[0x90, 60], &[0x40, 1, 2], &[0xF9], &[0xF0, 1]] {
            assert_eq!(from_bytes(m), None, "{m:x?}");
        }
    }

    #[test]
    fn the_time_is_when_it_was_played() {
        assert_eq!(event_host_ns(1_000_000, 900_000, 850_000), 950_000);
        assert_eq!(event_host_ns(1_000_000, 900_000, 900_000), 1_000_000);
        // Stamped after the queue was read: now, never later.
        assert_eq!(event_host_ns(1_000_000, 900_000, 950_000), 1_000_000);
        // Never 0, which means "now" to the engine.
        assert_eq!(event_host_ns(1_000, 900_000, 100), 1);
    }

    fn port(client: i32, client_name: &str, port: i32, port_name: &str) -> SeqPort {
        SeqPort {
            client,
            port,
            client_name: client_name.into(),
            port_name: port_name.into(),
            source: true,
            destination: true,
            no_export: false,
        }
    }

    #[test]
    fn ports_go_by_their_full_names() {
        let info = port_info(&port(20, "Keyboard", 0, "Keyboard MIDI 1"));
        assert_eq!(info.name, "Keyboard MIDI 1");
        assert_eq!(info.short, "");
        assert_eq!(info.unique_id, Some(20 * 256));
        let info = port_info(&port(130, "Synth", 2, "Port 0"));
        assert_eq!(info.name, "Synth Port 0");
        assert_eq!(info.unique_id, Some(130 * 256 + 2));
        assert_eq!(port_info(&port(24, " Pads ", 1, " Out ")).name, "Pads Out");
        assert_eq!(port_info(&port(24, "Pads", 1, "")).name, "Pads");
        assert_eq!(port_info(&port(24, "", 1, "Out")).name, "Out");
        assert_eq!(port_info(&port(24, "", 1, "")).name, "");
    }

    #[test]
    fn what_is_not_listed() {
        let own = [128, 131];
        let keyboard = port(20, "Keyboard", 0, "Keyboard MIDI 1");
        assert!(listed(&keyboard, &own, true) && listed(&keyboard, &own, false));
        let through = port(14, "Midi Through", 0, "Midi Through Port-0");
        assert!(listed(&through, &own, true), "a loopback bus stays");
        let system = port(0, "System", 1, "Announce");
        assert!(!listed(&system, &own, true));
        for c in own {
            assert!(!listed(&port(c, "VizDAW", 0, "VizDAW Out"), &own, true));
        }
        let bridge = port(129, "PipeWire-System", 0, "input");
        assert!(!listed(&bridge, &own, true) && !listed(&bridge, &own, false));
        let hidden = SeqPort {
            no_export: true,
            ..keyboard.clone()
        };
        assert!(!listed(&hidden, &own, true) && !listed(&hidden, &own, false));
        let read_only = SeqPort {
            destination: false,
            ..keyboard.clone()
        };
        assert!(listed(&read_only, &own, true) && !listed(&read_only, &own, false));
        let write_only = SeqPort {
            source: false,
            ..keyboard
        };
        assert!(!listed(&write_only, &own, true) && listed(&write_only, &own, false));
    }

    #[test]
    fn the_lists_keep_the_sequencers_order() {
        let mut nameless = port(25, "", 0, "");
        nameless.destination = false;
        let mut read_only = port(30, "Pads", 0, "Pads Out");
        read_only.destination = false;
        let ports = [
            port(0, "System", 0, "Timer"),
            port(20, "Keyboard", 0, "Keyboard MIDI 1"),
            nameless,
            read_only,
            port(128, "VizDAW", 0, "VizDAW Out"),
        ];
        let names = |v: Vec<((i32, i32), MidiPortInfo)>| {
            v.into_iter().map(|(a, p)| (a, p.name)).collect::<Vec<_>>()
        };
        assert_eq!(
            names(sources(&ports, &[128])),
            [
                ((20, 0), "Keyboard MIDI 1".to_string()),
                ((25, 0), String::new()),
                ((30, 0), "Pads Out".to_string()),
            ]
        );
        assert_eq!(
            names(destinations(&ports, &[128])),
            [((20, 0), "Keyboard MIDI 1".to_string())]
        );
    }
}
