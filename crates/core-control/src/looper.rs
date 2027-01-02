//! The looper's commands: their IDs and their parameters.

use crate::registry::{ArgValue, MAX_EXACT_ID, ParamKind, ParamSpec};

/// Every looper command, in registry order.
pub const IDS: &[&str] = &[
    "looper.loop_1",
    "looper.loop_2",
    "looper.stop",
    "looper.clear",
    "looper.clear_all",
    "looper.undo_layer",
    "looper.redo_layer",
    "looper.reverse",
    "looper.half",
    "looper.to_track",
    "looper.set_length",
    "looper.set_level",
    "looper.set_option",
    "looper.set_output",
    "looper.next_output",
];

const SLOT: ParamSpec = ParamSpec {
    name: "slot",
    kind: ParamKind::Int {
        min: 0,
        max: MAX_EXACT_ID,
    },
    required: false,
    help: "The looper's plug-in slot (default: the looper used last, or the only one).",
};

const LOOP: ParamSpec = ParamSpec {
    name: "loop",
    kind: ParamKind::Int { min: 1, max: 2 },
    required: false,
    help: "1 or 2 (default: the loop pressed last).",
};

pub(crate) const PRESS: &[ParamSpec] = &[SLOT];
pub(crate) const ONE_LOOP: &[ParamSpec] = &[SLOT, LOOP];

pub(crate) const TO_TRACK: &[ParamSpec] = &[
    SLOT,
    LOOP,
    ParamSpec {
        name: "split",
        kind: ParamKind::Flag,
        required: false,
        help: "One track for each layer (default false: one track).",
    },
];

pub(crate) const SET_LENGTH: &[ParamSpec] = &[
    SLOT,
    LOOP,
    ParamSpec {
        name: "unit",
        kind: ParamKind::Choice(&["bars", "beats", "free"]),
        required: true,
        help: "What the length is counted in; free: as long as it is played.",
    },
    ParamSpec {
        name: "count",
        kind: ParamKind::Int { min: 0, max: 32 },
        required: false,
        help: "How many bars or beats; 0 (the default) is Auto: until the second press.",
    },
];

pub(crate) const SET_LEVEL: &[ParamSpec] = &[
    SLOT,
    LOOP,
    ParamSpec {
        name: "db",
        kind: ParamKind::Text,
        required: true,
        help: "The loop's level in dB as text, -144 (silent) to 12.",
    },
];

pub(crate) const SET_OPTION: &[ParamSpec] = &[
    SLOT,
    ParamSpec {
        name: "option",
        kind: ParamKind::Choice(&["take_turns", "with_song", "stop_at"]),
        required: true,
        help: "take_turns: one loop plays at a time; with_song: the song's Play and Stop work the loops; stop_at: when a stopped loop falls silent.",
    },
    ParamSpec {
        name: "value",
        kind: ParamKind::Choice(&["on", "off", "now", "loop_end", "fade"]),
        required: true,
        help: "on or off; for stop_at now, loop_end or fade.",
    },
];

pub(crate) const SET_OUTPUT: &[ParamSpec] = &[
    SLOT,
    LOOP,
    ParamSpec {
        name: "to",
        kind: ParamKind::Choice(&["channel", "master", "bus"]),
        required: true,
        help: "channel: on through the looper's own channel; master; bus: the one `bus` names.",
    },
    ParamSpec {
        name: "bus",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_EXACT_ID,
        },
        required: false,
        help: "The bus's ID, with `to` bus. A bus that feeds the looper's channel is refused.",
    },
];

/// What is wrong with the arguments of `id`, beyond each one's kind.
pub(crate) fn problem(id: &str, args: &[(String, ArgValue)]) -> Option<String> {
    let text = |name: &str| {
        args.iter().find_map(|(n, v)| match v {
            ArgValue::Text(t) if n == name => Some(t.as_str()),
            _ => None,
        })
    };
    match id {
        "looper.set_level" => {
            let (min, max) = crate::registry::LEVEL_DB;
            let refused = crate::registry::decimal(text("db")?, min, max).err()?;
            Some(format!("`db` {refused}"))
        }
        "looper.set_option" => {
            let (option, value) = (text("option")?, text("value")?);
            let switch = matches!(value, "on" | "off");
            let words = if option == "stop_at" {
                "now, loop_end or fade"
            } else {
                "on or off"
            };
            (switch == (option == "stop_at"))
                .then(|| format!("`value` of {option} must be {words}"))
        }
        "looper.set_output" => {
            let bus = args.iter().any(|(n, _)| n == "bus");
            match (text("to")?, bus) {
                ("bus", false) => Some("give `bus`, the bus's ID".into()),
                ("channel" | "master", true) => Some("`bus` goes only with `to` bus".into()),
                _ => None,
            }
        }
        _ => None,
    }
}
