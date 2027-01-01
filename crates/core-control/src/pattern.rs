//! The pattern commands: their IDs, their parameters, the text of a row's
//! steps, and where they show (step sequencer design, "Co-Producer").

use crate::registry::{ArgValue, MAX_EXACT_ID, MAX_TICK, ParamKind, ParamSpec};

/// Whether the app offers patterns. While it does not, their commands show
/// only where the song has one.
pub const OFFERED: bool = false;

/// Every pattern command, in registry order.
pub const IDS: &[&str] = &[
    "pattern.get",
    "pattern.create",
    "pattern.set_steps",
    "pattern.set_row",
    "pattern.add_row",
    "pattern.remove_row",
    "pattern.row_up",
    "pattern.row_down",
    "pattern.spread",
    "pattern.turn",
    "pattern.set_swing",
    "pattern.to_notes",
    "pattern.from_notes",
    "pattern.select",
    "pattern.next_row",
    "pattern.previous_row",
    "pattern.next_step",
    "pattern.previous_step",
    "pattern.next_bar",
    "pattern.previous_bar",
    "pattern.show_repeats",
    "pattern.toggle_step",
    "pattern.velocity_up",
    "pattern.velocity_down",
    "pattern.repeats_up",
    "pattern.repeats_down",
    "pattern.longer",
    "pattern.shorter",
    "pattern.next_size",
    "pattern.rename_row",
    "pattern.change_note",
    "pattern.hit_length",
    "pattern.mute_row",
    "pattern.fewer_hits",
    "pattern.more_hits",
    "pattern.swing_up",
    "pattern.swing_down",
    "pattern.step_1",
    "pattern.step_2",
    "pattern.step_3",
    "pattern.step_4",
    "pattern.step_5",
    "pattern.step_6",
    "pattern.step_7",
    "pattern.step_8",
    "pattern.step_9",
    "pattern.step_10",
    "pattern.step_11",
    "pattern.step_12",
    "pattern.step_13",
    "pattern.step_14",
    "pattern.step_15",
    "pattern.step_16",
];

/// Which step of the bar shown command `id` turns on or off (from 1):
/// `pattern.step_5`.
pub fn step_number(id: &str) -> Option<usize> {
    let n = id.strip_prefix("pattern.step_")?.parse().ok()?;
    IDS.contains(&id).then_some(n)
}

/// The commands that open the Step Editor.
pub const EDITOR_IDS: &[&str] = &["editors.step_editor", "editors.step_editor_window"];

/// The commands that change the step or row selected in the Step Editor,
/// which Co-Producer never runs: it cannot see what is selected.
pub const SELECTED_IDS: &[&str] = &[
    "pattern.toggle_step",
    "pattern.velocity_up",
    "pattern.velocity_down",
    "pattern.repeats_up",
    "pattern.repeats_down",
    "pattern.longer",
    "pattern.shorter",
    "pattern.next_size",
    "pattern.rename_row",
    "pattern.change_note",
    "pattern.hit_length",
    "pattern.mute_row",
    "pattern.fewer_hits",
    "pattern.more_hits",
    "pattern.swing_up",
    "pattern.swing_down",
    "pattern.step_1",
    "pattern.step_2",
    "pattern.step_3",
    "pattern.step_4",
    "pattern.step_5",
    "pattern.step_6",
    "pattern.step_7",
    "pattern.step_8",
    "pattern.step_9",
    "pattern.step_10",
    "pattern.step_11",
    "pattern.step_12",
    "pattern.step_13",
    "pattern.step_14",
    "pattern.step_15",
    "pattern.step_16",
];

/// Why Co-Producer cannot run one of [`SELECTED_IDS`], after its ID.
pub const SELECTED_REFUSED: &str =
    "acts on the selected step or row: use pattern.set_steps, pattern.set_row or pattern.set_swing";

/// Whether lists leave command `id` out; `in_song`: the song has a pattern.
pub fn is_hidden(id: &str, in_song: bool) -> bool {
    !OFFERED && !in_song && (IDS.contains(&id) || EDITOR_IDS.contains(&id))
}

/// Whether command `id` needs values which a key or a button cannot give.
/// The others act on what the Step Editor used last has selected.
pub fn needs_targets(id: &str) -> bool {
    matches!(
        id,
        "pattern.set_steps" | "pattern.set_row" | "pattern.set_swing"
    )
}

/// The step sizes, longest first, as the core labels them.
pub const SIZES: &[&str] = &[
    "1/4", "1/4T", "1/8", "1/8T", "1/16", "1/16T", "1/32", "1/32T",
];

/// The most steps a row has.
pub const MAX_STEPS: usize = 64;

/// A row's steps as text: one entry per step, separated by spaces: `.` is
/// off, `100` a hit's velocity (1 to 127), `100x3` three even hits (1 to 8)
/// in the step. Each comes back as (velocity, hits), velocity 0 for off; a
/// refusal names the entry.
pub fn parse_steps(text: &str) -> Result<Vec<(u8, u8)>, String> {
    let digits = |t: &str, max: u8| {
        let plain = !t.is_empty() && t.len() <= 3 && t.bytes().all(|b| b.is_ascii_digit());
        let n = plain.then(|| t.parse::<u8>().ok()).flatten();
        n.filter(|n| (1..=max).contains(n))
    };
    let mut out = Vec::new();
    for (i, entry) in text.split_whitespace().enumerate() {
        let named = || {
            let shown = crate::protocol::truncate(entry, 32);
            format!("entry {} ({shown:?})", i + 1)
        };
        if i == MAX_STEPS {
            return Err(format!(
                "{} is one too many: a row has at most {MAX_STEPS} steps",
                named()
            ));
        }
        if entry == "." {
            out.push((0, 1));
            continue;
        }
        let (velocity, hits) = entry.split_once('x').unwrap_or((entry, "1"));
        let Some(step) = digits(velocity, 127).zip(digits(hits, 8)) else {
            return Err(format!(
                "{} is not a step: give . for off, a velocity 1 to 127, or a velocity and 1 to 8 repeats such as 100x3",
                named()
            ));
        };
        out.push(step);
    }
    if out.is_empty() {
        return Err("give one entry for each step, separated by spaces".into());
    }
    Ok(out)
}

/// The text [`parse_steps`] reads as `steps`.
pub fn steps_text(steps: &[(u8, u8)]) -> String {
    let entries: Vec<String> = steps
        .iter()
        .map(|step| match step {
            (0, _) => ".".to_owned(),
            (velocity, 1) => velocity.to_string(),
            (velocity, hits) => format!("{velocity}x{hits}"),
        })
        .collect();
    entries.join(" ")
}

const fn param(name: &'static str, kind: ParamKind, help: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        kind,
        required: false,
        help,
    }
}

const fn needed(p: ParamSpec) -> ParamSpec {
    ParamSpec {
        required: true,
        ..p
    }
}

const ID: ParamKind = ParamKind::Int {
    min: 0,
    max: MAX_EXACT_ID,
};

const REGION: ParamSpec = param(
    "region",
    ID,
    "The pattern's region (required): its `event` in state.get regions.",
);
const ROW: ParamSpec = param(
    "row",
    ID,
    "The row's ID in that region's pattern (required), from pattern.get. Another pattern can have a row with the same ID.",
);
const NOTE: ParamKind = ParamKind::Int { min: 0, max: 127 };

pub(crate) const ONE_REGION: &[ParamSpec] = &[REGION];
pub(crate) const ONE_ROW: &[ParamSpec] = &[REGION, ROW];

pub(crate) const FROM_NOTES: &[ParamSpec] = &[param(
    "region",
    ID,
    "The MIDI region (required): its `event` in state.get regions.",
)];

pub(crate) const CREATE: &[ParamSpec] = &[
    param(
        "track",
        ID,
        "The MIDI or instrument track's ID (required), from state.get document.",
    ),
    param(
        "tick",
        ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        "Where the region starts (required); 15360 ticks per quarter note.",
    ),
    param(
        "length",
        ParamKind::Int {
            min: 1,
            max: MAX_TICK,
        },
        "The region's length in ticks (required).",
    ),
    param("name", ParamKind::Text, "The region's name."),
];

pub(crate) const SET_STEPS: &[ParamSpec] = &[
    REGION,
    ROW,
    needed(param(
        "steps",
        ParamKind::Text,
        "The whole row, one entry for each of its steps, separated by spaces: . is off, 100 is a hit of that velocity (1 to 127), 100x3 is 3 repeats in the step (1 to 8).",
    )),
];

pub(crate) const SET_ROW: &[ParamSpec] = &[
    REGION,
    ROW,
    param("name", ParamKind::Text, "The row's name."),
    param("note", NOTE, "The note the row plays."),
    param(
        "steps",
        ParamKind::Int { min: 1, max: 64 },
        "How many steps the row has: new ones are off, and the last ones go.",
    ),
    param(
        "size",
        ParamKind::Choice(SIZES),
        "How long each step is; T is a triplet.",
    ),
    param(
        "hit_length",
        ParamKind::Int { min: 1, max: 100 },
        "How long a hit is, in percent of its step.",
    ),
    param("mute", ParamKind::Flag, "The row is silent."),
];

pub(crate) const ADD_ROW: &[ParamSpec] = &[
    REGION,
    param(
        "note",
        NOTE,
        "The note the row plays (default: the next free drum note).",
    ),
    param(
        "name",
        ParamKind::Text,
        "The row's name (default: its note's).",
    ),
];

pub(crate) const SPREAD: &[ParamSpec] = &[
    REGION,
    ROW,
    needed(param(
        "hits",
        ParamKind::Int { min: 0, max: 64 },
        "How many hits the row gets, as evenly as they go.",
    )),
];

pub(crate) const TURN: &[ParamSpec] = &[
    REGION,
    ROW,
    needed(param(
        "by",
        ParamKind::Int { min: -64, max: 64 },
        "How many steps later; earlier below 0. What leaves one end comes in at the other.",
    )),
];

pub(crate) const SET_SWING: &[ParamSpec] = &[
    REGION,
    needed(param(
        "swing",
        ParamKind::Int { min: 50, max: 75 },
        "50 is straight, 67 a triplet feel.",
    )),
];

pub(crate) const SELECT: &[ParamSpec] = &[
    param(
        "region",
        ID,
        "The pattern's region: its `event` in state.get regions (default: the pattern open in the Step Editor).",
    ),
    param(
        "row",
        ID,
        "The row's ID in that pattern, from pattern.get (default: the selected row).",
    ),
    param(
        "step",
        ParamKind::Int { min: 1, max: 64 },
        "The step, counted from 1 as the Step Editor names it (default: the selected step).",
    ),
];

pub(crate) const SHOW_REPEATS: &[ParamSpec] = &[param(
    "on",
    ParamKind::Flag,
    "Show the repeats, or the velocity (default: the other one).",
)];

pub(crate) const RENAME_ROW: &[ParamSpec] = &[param("name", ParamKind::Text, "The row's name.")];

pub(crate) const CHANGE_NOTE: &[ParamSpec] = &[param("note", NOTE, "The note the row plays.")];

pub(crate) const HIT_LENGTH: &[ParamSpec] = &[param(
    "percent",
    ParamKind::Int { min: 1, max: 100 },
    "How long a hit is, in percent of its step.",
)];

/// What is wrong with the arguments of `id`, beyond each one's kind.
pub(crate) fn problem(id: &str, args: &[(String, ArgValue)]) -> Option<String> {
    match id {
        "pattern.set_steps" => args.iter().find_map(|(n, v)| match v {
            ArgValue::Text(t) if n == "steps" => {
                let refused = parse_steps(t).err()?;
                Some(format!("`steps`: {refused}"))
            }
            _ => None,
        }),
        "pattern.set_row" => args
            .iter()
            .all(|(n, _)| matches!(n.as_str(), "region" | "row"))
            .then(|| {
                "give at least one of `name`, `note`, `steps`, `size`, `hit_length` and `mute`"
                    .to_owned()
            }),
        _ => None,
    }
}
