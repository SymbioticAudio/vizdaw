//! The looper's commands: their IDs, their parameters, and where they show.

use crate::registry::{ArgValue, MAX_EXACT_ID, ParamKind, ParamSpec};

/// Whether the Plugin Manager and the insert menus offer the looper. While
/// they do not, its commands show only beside a looper that is in the song.
/// (`core-ffi` checks that it is the host's `LOOPER_OFFERED`.)
pub const OFFERED: bool = false;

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
];

/// Whether lists leave command `id` out; `in_song`: the song has a looper.
pub fn is_hidden(id: &str, in_song: bool) -> bool {
    !OFFERED && !in_song && IDS.contains(&id)
}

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
        _ => None,
    }
}
