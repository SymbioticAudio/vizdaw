//! The command registry (spec §6, plan 4f): every command of the app,
//! menu item or not, by a stable ID, with its menu (or group), title,
//! default keys, where its keys are live, parameters and the dialogs its
//! parameters answer. `command.run` runs these; [`crate::bindings`] binds
//! keys to them.

use crate::error::{ControlError, ErrorCode};
use crate::keys::{KeyStroke, Modifiers, named_key};
use crate::params::{MAX_PATH, MAX_STRING, Params};
use crate::{looper, pattern};
use serde_json::{Map, Value, json};

/// A parameter's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    /// A string of at most [`MAX_STRING`] characters.
    Text,
    /// An absolute path ending in `.{0}`.
    Path(&'static str),
    /// true or false.
    Flag,
    /// One of these strings.
    Choice(&'static [&'static str]),
    /// An integer in `min..=max`.
    Int {
        /// Smallest.
        min: i64,
        /// Largest.
        max: i64,
    },
    /// An integer in `min..=max`, or null: null is a value (it reaches the
    /// app as the text [`NULL_TEXT`]), not an absent key.
    IntOrNull {
        /// Smallest.
        min: i64,
        /// Largest.
        max: i64,
    },
    /// An absolute path with any extension.
    File,
    /// One of `values`, or `prefix` followed by 1 to [`MAX_SLUG`] lowercase
    /// ASCII letters, digits and inner hyphens (a user theme, plan 7b).
    ChoiceOrPrefixed {
        /// The fixed choices.
        values: &'static [&'static str],
        /// What starts an open-ended choice (`user.`).
        prefix: &'static str,
    },
}

/// The longest slug after a [`ParamKind::ChoiceOrPrefixed`] prefix.
pub const MAX_SLUG: usize = 64;

/// `s` is 1 to [`MAX_SLUG`] lowercase ASCII letters, digits and hyphens,
/// starting and ending with a letter or digit.
pub fn is_slug(s: &str) -> bool {
    let b = s.as_bytes();
    let alnum = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !b.is_empty()
        && b.len() <= MAX_SLUG
        && b.iter().all(|c| alnum(c) || *c == b'-')
        && b.first().is_some_and(alnum)
        && b.last().is_some_and(alnum)
}

/// One parameter of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamSpec {
    /// Its name in `params`.
    pub name: &'static str,
    /// Its type.
    pub kind: ParamKind,
    /// It must be given.
    pub required: bool,
    /// One line for `commands.list`.
    pub help: &'static str,
}

/// A dialog a command opens from the menu; a programmatic call takes its
/// answers as parameters instead (spec §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogSpec {
    /// The dialog's title, as errors name it.
    pub name: &'static str,
    /// When the menu command opens it.
    pub when: &'static str,
    /// The menu command always opens it: without one of `answered_by`
    /// the call fails before it reaches the app.
    pub always: bool,
    /// The parameters that answer it.
    pub answered_by: &'static [&'static str],
}

/// Where a command's keys are live (plan 4f Ruling 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyContext {
    /// In every VizDAW window that shows a document.
    Global,
    /// Only while step entry is on; there it wins over a global key.
    StepEntry,
    /// Only while the Step Editor has the keyboard; there it wins over a
    /// global key, and step entry's wins over it.
    StepEditor,
}

impl KeyContext {
    /// Its name in `commands.list`.
    pub fn name(self) -> &'static str {
        match self {
            KeyContext::Global => "global",
            KeyContext::StepEntry => "step_entry",
            KeyContext::StepEditor => "step_editor",
        }
    }
}

/// What a command does to the composer's work, for the Co-Producer gate
/// (Co-Producer spec §6.5, plan 8a Ruling 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Class {
    /// Reads or plays; changes nothing.
    Read,
    /// Creates something new.
    Add,
    /// Changes something that exists.
    Change,
    /// Deletes something.
    Remove,
    /// Writes files outside the project, never over one.
    Outward,
    /// Never run by Co-Producer.
    Refused,
}

impl Class {
    /// Its name in `commands.list`.
    pub fn name(self) -> &'static str {
        match self {
            Class::Read => "read",
            Class::Add => "add",
            Class::Change => "change",
            Class::Remove => "remove",
            Class::Outward => "outward",
            Class::Refused => "refused",
        }
    }
}

/// A command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    /// Stable ID (`transport.play_stop`).
    pub id: &'static str,
    /// The menu it is in (for a command without a menu item, the group the
    /// Keys settings list it under).
    pub menu: &'static str,
    /// Its menu title.
    pub title: &'static str,
    /// Its default shortcut, if any (shown in its menu item).
    pub shortcut: Option<&'static str>,
    /// More default keys (a keypad twin); never shown in menus.
    pub extra_keys: &'static [&'static str],
    /// It has a menu item (false: keys, the Keys settings and the channel
    /// only).
    pub menu_item: bool,
    /// Where its keys are live.
    pub context: KeyContext,
    /// It acts on a document (the target window's, else the front one's).
    pub document: bool,
    /// Its parameters.
    pub params: &'static [ParamSpec],
    /// The dialogs its parameters answer.
    pub dialogs: &'static [DialogSpec],
    /// Its default keys give way to a key the user's keys file gives
    /// another command (plan 7d controller ruling I3): true only for
    /// commands whose defaults came after users had keys files.
    pub yields: bool,
    /// Its Co-Producer class (plan 8a Ruling 5); [`Class::Refused`] unless
    /// the entry says otherwise.
    pub class: Class,
    /// One line on what it does, for `commands.list` (empty: none given).
    pub help: &'static str,
}

/// What a null [`ParamKind::IntOrNull`] value reaches the app as.
pub const NULL_TEXT: &str = "none";

/// A validated `command.run` argument.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ArgValue {
    /// A string (paths too).
    Text(String),
    /// A flag.
    Flag(bool),
    /// An integer.
    Int(i64),
}

const fn cmd(
    id: &'static str,
    menu: &'static str,
    title: &'static str,
    shortcut: Option<&'static str>,
    document: bool,
) -> CommandSpec {
    CommandSpec {
        id,
        menu,
        title,
        shortcut,
        extra_keys: &[],
        menu_item: true,
        context: KeyContext::Global,
        document,
        params: &[],
        dialogs: &[],
        yields: false,
        class: Class::Refused,
        help: "",
    }
}

const OPEN_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::Path("vizdaw"),
        required: false,
        help: "The .vizdaw package to open (answers the Open dialog).",
    },
    ParamSpec {
        name: "plugins",
        kind: ParamKind::Choice(&["normal", "off", "disable"]),
        required: false,
        help: "After a crash: open normally, with plugins off, or disable the plugins that were loading.",
    },
    ParamSpec {
        name: "restore_autosave",
        kind: ParamKind::Flag,
        required: false,
        help: "A newer autosave exists: true restores it, false opens the last save.",
    },
];

/// The dialogs `file.open` and `app.open` answer.
pub const OPEN_DIALOGS: &[DialogSpec] = &[
    DialogSpec {
        name: "Open",
        when: "always",
        always: true,
        answered_by: &["path"],
    },
    DialogSpec {
        name: "Open with Plugins Off?",
        when: "VizDAW quit unexpectedly while the project was open, or Shift is held",
        always: false,
        answered_by: &["plugins"],
    },
    DialogSpec {
        name: "Restore Autosave",
        when: "the project has an autosave newer than its last save",
        always: false,
        answered_by: &["restore_autosave"],
    },
];

const SAVE_PATH: &[ParamSpec] = &[ParamSpec {
    name: "path",
    kind: ParamKind::Path("vizdaw"),
    required: false,
    help: "Where to save (answers the Save dialog).",
}];

const KEYS_PATH: &[ParamSpec] = &[ParamSpec {
    name: "path",
    kind: ParamKind::Path("vizkeys"),
    required: false,
    help: "The key bindings file (answers the dialog).",
}];

/// `c` without a menu item: keys, the Keys settings and the channel only.
const fn key_only(c: CommandSpec) -> CommandSpec {
    CommandSpec {
        menu_item: false,
        ..c
    }
}

/// A step entry key's command (plan 4f Ruling 12): live only during step
/// entry, with a keypad twin.
const fn step(
    id: &'static str,
    title: &'static str,
    key: &'static str,
    keypad: &'static [&'static str],
) -> CommandSpec {
    CommandSpec {
        extra_keys: keypad,
        context: KeyContext::StepEntry,
        ..cmd(id, "Step", title, Some(key), true)
    }
}

/// `c` on `key`, live only while the Step Editor has the keyboard.
const fn editor_key(key: &'static str, c: CommandSpec) -> CommandSpec {
    CommandSpec {
        shortcut: Some(key),
        context: KeyContext::StepEditor,
        ..key_only(c)
    }
}

/// "Step N": for a pad, step N of the bar shown.
const fn pad_step(id: &'static str, title: &'static str) -> CommandSpec {
    CommandSpec {
        help: "Turns this step of the bar shown on or off in the selected row. Give a pad each of the sixteen in Settings \u{203A} Keys.",
        ..key_only(cmd(id, "Pattern", title, None, true))
    }
}

/// A numbered locator's command (plan 4f Ruling 7), of `class`.
const fn locator(
    class: Class,
    id: &'static str,
    title: &'static str,
    key: &'static str,
) -> CommandSpec {
    CommandSpec {
        class,
        ..key_only(cmd(id, "Locators", title, Some(key), true))
    }
}

const HELP_SEARCH_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "query",
    kind: ParamKind::Text,
    required: false,
    help: "Words to search the manual for (typed into its search field).",
}];

const HELP_MANUAL_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "page",
    kind: ParamKind::Text,
    required: false,
    help: "A manual page, such as mixer, or mixer#sends.",
}];

const COMMAND_ID_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "command",
    kind: ParamKind::Text,
    required: true,
    help: "A command ID from commands.list.",
}];

const ON: &[ParamSpec] = &[ParamSpec {
    name: "on",
    kind: ParamKind::Flag,
    required: false,
    help: "Set on or off; absent toggles.",
}];

/// The built-in themes' IDs (symbiotic-design 0.2.1 `Theme.all`; a Swift
/// test pins the two lists together).
pub const THEME_IDS: &[&str] = &[
    "classic-light",
    "studio-dark",
    "flat",
    "console",
    "symbiotic",
    "eg13",
];

/// The prefix of a user theme's ID (controller ruling R-UT).
pub const USER_THEME_PREFIX: &str = "user.";

/// `plugins.new_channel_eq`'s parameter (plan 6g Task 4).
const NEW_CHANNEL_EQ_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "on",
    kind: ParamKind::Flag,
    required: true,
    help: "Put an EQ on new channels (on) or not (off).",
}];

/// `plugins.show_panels`'s parameter.
const SHOW_PANELS_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "on",
    kind: ParamKind::Flag,
    required: false,
    help: "Show the built-in plug-ins' panels (on) or their parameter lists (off); without it, the other one.",
}];

/// `plugins.install_multiq`'s parameter (plan 6g Task 4).
#[cfg(feature = "multiq-install")]
const INSTALL_MULTIQ_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "replace",
    kind: ParamKind::Flag,
    required: false,
    help: "Replace a Multi-Q.component already in the Components folder (answers the dialog).",
}];

/// `plugins.default_eq`'s parameter (plan 6g-2 Ruling 7).
const PLUGINS_DEFAULT_EQ_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "plugin",
    kind: ParamKind::Text,
    required: true,
    help: "builtin:channel-eq (the default), multi-q, or clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID> of an installed effect (see the Plugin Manager).",
}];

/// `settings.co_producer`'s parameter (plan 8a Ruling 10).
const CO_PRODUCER_SWITCH_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "on",
    kind: ParamKind::Flag,
    required: true,
    help: "Turn Co-Producer on (true) or off (false).",
}];

/// `settings.co_producer_metrics`'s parameter (plan 8f Ruling 1).
const METRICS_SWITCH_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "on",
    kind: ParamKind::Flag,
    required: true,
    help: "Turn time counting on (true) or off (false).",
}];

/// The time-counting switch's ID (plan 8f Ruling 1).
pub const METRICS_SETTING: &str = "settings.co_producer_metrics";
/// Delete All Time Records' ID (plan 8f Ruling 1).
pub const DELETE_TIME_RECORDS: &str = "settings.delete_time_records";

/// `settings.co_producer_answer`'s parameters (plan 8b Ruling 11): the
/// e2e's answer to VizDAW's own approval sheet.
const CO_PRODUCER_ANSWER_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "allow",
        kind: ParamKind::Flag,
        required: true,
        help: "Allow (true) or Don't Allow (false) the change the open Co-Producer approval sheet asks about.",
    },
    ParamSpec {
        name: "always",
        kind: ParamKind::Flag,
        required: false,
        help: "With allow: tick Always allow for the asking app.",
    },
    ParamSpec {
        name: "confirm",
        kind: ParamKind::Flag,
        required: false,
        help: "With always, for an app VizDAW cannot verify: Always Allow Anyway on the warning.",
    },
];

/// `file.open_copy`'s parameter (plan 8a Ruling 9).
const OPEN_COPY_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "path",
    kind: ParamKind::Path("vizdaw"),
    required: false,
    help: "The Co-Producer copy to open as a new untitled project (answers the Open dialog).",
}];

/// `mixer.new_bus`'s parameters (plan 6g-2 Ruling 7).
const MIXER_NEW_BUS_PARAMS: &[ParamSpec] = &[
    opt_id_param(
        "strip",
        "The strip whose new send feeds the bus (see state.get mixer); absent: a bus with no send.",
    ),
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: false,
        help: "The bus's name (default: the next free Bus N).",
    },
];

/// A required strip ID of `mixer.make_mine` and `mixer.set_colour`
/// (plan 8b Ruling 9).
const STRIP_PARAM: ParamSpec = ParamSpec {
    name: "strip",
    kind: ParamKind::Int {
        min: 1,
        max: i64::MAX / 2,
    },
    required: true,
    help: "The strip (see state.get mixer).",
};

/// `mixer.make_mine` (plan 8b Ruling 1).
const MIXER_MAKE_MINE_PARAMS: &[ParamSpec] = &[STRIP_PARAM];

/// The strip colours `mixer.set_colour` takes (plan 8b Ruling 3): `none`
/// clears the strip's own colour.
pub const STRIP_COLOURS: &[&str] = &[
    "none", "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink",
];

/// `mixer.set_colour` (plan 8b Ruling 3).
const MIXER_SET_COLOUR_PARAMS: &[ParamSpec] = &[
    STRIP_PARAM,
    ParamSpec {
        name: "colour",
        kind: ParamKind::Choice(STRIP_COLOURS),
        required: true,
        help: "The strip's colour; none clears it.",
    },
];

/// The largest strip, slot, bus or index plan 8d's mixer commands take:
/// the largest integer a JSON number carries exactly (2^53 − 1).
pub const MAX_EXACT_ID: i64 = (1 << 53) - 1;

/// The longest plug-in reference, in characters (plan 8d Ruling 3).
pub const PLUGIN_REF_MAX: usize = 512;

/// Plan 8d Ruling 1's commands: the twelve mixer edits, then
/// `track.set_instrument` (stems import) and `track.new_plugin_instrument`.
pub const MIXER_IDS: &[&str] = &[
    "mixer.set_strip",
    "mixer.set_output",
    "mixer.add_send",
    "mixer.set_send",
    "mixer.remove_send",
    "mixer.add_insert",
    "mixer.remove_insert",
    "mixer.move_insert",
    "mixer.set_bypass",
    "mixer.set_eq",
    "mixer.set_param",
    "mixer.remove_bus",
    // Gap slice Task 16.
    "mixer.set_sidechain",
    "mixer.replace_insert",
    "automation.set_mode",
    // Plugin-suite Task 6.
    "mixer.load_preset",
    "track.set_instrument",
    "track.new_plugin_instrument",
];

/// A fader or send level's range in dB (plan 8d Ruling 1; −144 is −∞).
pub(crate) const LEVEL_DB: (f64, f64) = (-144.0, 12.0);

/// `mixer.set_param`'s `value` range in the registry: everything
/// [`decimal`]'s shape can spell. The plug-in's own range is the app's
/// check.
const PARAM_VALUE: (f64, f64) = (-1_000_000.0, 1_000_000.0);

/// Ruling 1: `-?[0-9]{1,6}(\.[0-9]{1,6})?` within `min..=max`; the message
/// names the range. So exponents, `NaN`, `inf`, a leading `+`, hex, a
/// comma, spaces and the empty text are all refused.
pub fn decimal(text: &str, min: f64, max: f64) -> Result<f64, String> {
    let refuse = || format!("must be a plain decimal from {min} to {max}, such as \"-6.5\"");
    let digits = |s: &str| (1..=6).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let body = text.strip_prefix('-').unwrap_or(text);
    let shaped = match body.split_once('.') {
        Some((whole, frac)) => digits(whole) && digits(frac),
        None => digits(body),
    };
    if !shaped {
        return Err(refuse());
    }
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() && (min..=max).contains(&v) => Ok(v),
        _ => Err(refuse()),
    }
}

/// A required mixer target of plan 8d (a strip, slot or bus): 1 to
/// [`MAX_EXACT_ID`].
const fn mixer_id(name: &'static str, help: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        kind: ParamKind::Int {
            min: 1,
            max: MAX_EXACT_ID,
        },
        required: true,
        help,
    }
}

/// An optional [`mixer_id`].
const fn opt_mixer_id(name: &'static str, help: &'static str) -> ParamSpec {
    ParamSpec {
        required: false,
        ..mixer_id(name, help)
    }
}

const MIXER_STRIP: ParamSpec = mixer_id("strip", "The strip (see state.get mixer).");
/// A song's first plug-in is slot 0 (`Counters::plugin` starts at 0), so
/// a slot is 0 to [`MAX_EXACT_ID`] (slice 10a).
const MIXER_SLOT: ParamSpec = ParamSpec {
    kind: ParamKind::Int {
        min: 0,
        max: MAX_EXACT_ID,
    },
    ..mixer_id(
        "slot",
        "The plug-in slot: an insert, an EQ or an instrument (see state.get mixer).",
    )
};

/// `mixer.set_strip` (plan 8d Ruling 1).
const MIXER_SET_STRIP_PARAMS: &[ParamSpec] = &[
    MIXER_STRIP,
    ParamSpec {
        name: "gain_db",
        kind: ParamKind::Text,
        required: false,
        help: "The fader in dB as text, -144 (silent) to 12, such as \"-6.5\". At least one of gain_db, pan, mute and solo is required.",
    },
    ParamSpec {
        name: "pan",
        kind: ParamKind::Int {
            min: -100,
            max: 100,
        },
        required: false,
        help: "Pan in percent, -100 (left) to 100 (right); 0 is the centre.",
    },
    ParamSpec {
        name: "mute",
        kind: ParamKind::Flag,
        required: false,
        help: "Mute (true) or unmute (false).",
    },
    ParamSpec {
        name: "solo",
        kind: ParamKind::Flag,
        required: false,
        help: "Solo (true) or unsolo (false).",
    },
    ALONE,
];

/// `mixer.set_strip`'s and `automation.gesture`'s `alone`
/// (groups-vcas-transport): the strip moves without its group.
const ALONE: ParamSpec = ParamSpec {
    name: "alone",
    kind: ParamKind::Flag,
    required: false,
    help: "true moves this strip only: its group does not follow (default false).",
};

/// `mixer.set_output` (plan 8d Ruling 1).
const MIXER_SET_OUTPUT_PARAMS: &[ParamSpec] = &[
    MIXER_STRIP,
    ParamSpec {
        name: "bus",
        kind: ParamKind::IntOrNull {
            min: 1,
            max: MAX_EXACT_ID,
        },
        required: true,
        help: "The bus strip to route to, or null for master.",
    },
];

const SEND_LEVEL: ParamSpec = ParamSpec {
    name: "level_db",
    kind: ParamKind::Text,
    required: false,
    help: "The send level in dB as text, -144 (silent) to 12 (default \"0\").",
};

const PRE_FADER: ParamSpec = ParamSpec {
    name: "pre_fader",
    kind: ParamKind::Flag,
    required: false,
    help: "Send before the fader (default false: after it).",
};

const SEND_INDEX: ParamSpec = mixer_id("index", "The send, counting from 1 (see state.get mixer).");

/// `mixer.add_send` (plan 8d Ruling 1).
const MIXER_ADD_SEND_PARAMS: &[ParamSpec] = &[
    MIXER_STRIP,
    mixer_id("bus", "The bus strip the send feeds."),
    SEND_LEVEL,
    PRE_FADER,
];

/// `mixer.set_send` (plan 8d Ruling 1).
const MIXER_SET_SEND_PARAMS: &[ParamSpec] = &[
    MIXER_STRIP,
    SEND_INDEX,
    ParamSpec {
        help: "The send level in dB as text, -144 (silent) to 12. At least one of level_db, pre_fader and enabled is required.",
        ..SEND_LEVEL
    },
    ParamSpec {
        help: "Send before the fader (true) or after it (false).",
        ..PRE_FADER
    },
    ParamSpec {
        name: "enabled",
        kind: ParamKind::Flag,
        required: false,
        help: "Turn the send on (true) or off (false).",
    },
];

/// `mixer.remove_send` (plan 8d Ruling 1).
const MIXER_REMOVE_SEND_PARAMS: &[ParamSpec] = &[MIXER_STRIP, SEND_INDEX];

const PLUGIN_REF: ParamSpec = ParamSpec {
    name: "plugin",
    kind: ParamKind::Text,
    required: true,
    help: "multi-q, builtin:<id> of a built-in effect (such as builtin:compressor), or clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID> of an installed effect (see co_producer.plugins).",
};

/// `mixer.add_insert` (plan 8d Ruling 1).
const MIXER_ADD_INSERT_PARAMS: &[ParamSpec] = &[
    MIXER_STRIP,
    PLUGIN_REF,
    opt_mixer_id(
        "index",
        "Where the insert goes, counting from 1 (default: after the last).",
    ),
];

/// `mixer.remove_insert` (plan 8d Ruling 1).
const MIXER_SLOT_PARAMS: &[ParamSpec] = &[MIXER_SLOT];

/// `mixer.move_insert` (plan 8d Ruling 1).
const MIXER_MOVE_INSERT_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    mixer_id(
        "index",
        "The insert's new place on its own strip, counting from 1.",
    ),
];

/// `mixer.set_bypass` (plan 8d Ruling 1).
const MIXER_SET_BYPASS_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    ParamSpec {
        name: "bypass",
        kind: ParamKind::Flag,
        required: true,
        help: "Bypass the insert (true) or turn it back on (false).",
    },
];

/// `mixer.set_eq` (plan 8d Ruling 1; gap slice M9: `none` removes it).
const MIXER_SET_EQ_PARAMS: &[ParamSpec] = &[
    MIXER_STRIP,
    ParamSpec {
        help: "The strip's EQ: multi-q, builtin:<id> of a built-in effect (such as builtin:channel-eq), or clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID> of an installed effect (see co_producer.plugins); `none` removes the EQ.",
        ..PLUGIN_REF
    },
];

/// `mixer.set_sidechain` (gap slice H7).
const MIXER_SET_SIDECHAIN_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    ParamSpec {
        name: "source",
        kind: ParamKind::Text,
        required: true,
        help: "The strip whose post-fader output feeds the plug-in's sidechain input (a strip ID), or `none` for no sidechain.",
    },
];

/// `mixer.replace_insert` (gap slice M9).
const MIXER_REPLACE_INSERT_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    ParamSpec {
        help: "The effect that takes the insert's place: multi-q, builtin:<id> of a built-in effect, or clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID> of an installed effect (see co_producer.plugins).",
        ..PLUGIN_REF
    },
];

/// `mixer.set_param` (plan 8d Ruling 1).
const MIXER_SET_PARAM_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    ParamSpec {
        name: "param",
        kind: ParamKind::Int {
            min: 0,
            max: u32::MAX as i64,
        },
        required: true,
        help: "The parameter's id (see co_producer.params).",
    },
    ParamSpec {
        name: "value",
        kind: ParamKind::Text,
        required: true,
        help: "The value as text, such as \"0.75\", within the parameter's own range; a stepped parameter takes whole values.",
    },
];

/// `mixer.load_preset`: a factory preset of a built-in effect, or one of
/// the user's own of any plug-in, by name.
const MIXER_LOAD_PRESET_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    ParamSpec {
        name: "preset",
        kind: ParamKind::Text,
        required: true,
        help: "A preset name, as plugin_params lists it.",
    },
    ParamSpec {
        name: "from",
        kind: ParamKind::Choice(&["factory", "yours"]),
        required: false,
        help: "factory or yours: which list the name is in (default: the factory one, if there is one).",
    },
];

/// The commands on the user's own preset files, beside
/// `mixer.load_preset`. They change no song, so they are none of
/// [`MIXER_IDS`].
pub const PRESET_IDS: &[&str] = &[
    "mixer.save_preset",
    "mixer.rename_preset",
    "mixer.delete_preset",
];

/// One of the user's presets.
const OWN_PRESET: ParamSpec = ParamSpec {
    name: "preset",
    kind: ParamKind::Text,
    required: true,
    help: "The name of one of your presets for the slot's plug-in.",
};

const SAVE_PRESET_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: false,
        help: "The new preset's name, at most 100 characters; not a factory preset's.",
    },
    ParamSpec {
        name: "replace",
        kind: ParamKind::Flag,
        required: false,
        help: "Replace your preset of this name; the old one goes to the Trash. Without it a taken name is refused.",
    },
];

const RENAME_PRESET_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    OWN_PRESET,
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: false,
        help: "The new name, at most 100 characters; not one that is taken.",
    },
];

const DELETE_PRESET_PARAMS: &[ParamSpec] = &[
    MIXER_SLOT,
    ParamSpec {
        required: false,
        ..OWN_PRESET
    },
];

/// The dialogs of [`PRESET_IDS`], one each in that order.
pub const PRESET_DIALOGS: [&[DialogSpec]; 3] = [
    &[DialogSpec {
        name: "Save Preset",
        when: "always",
        always: true,
        answered_by: &["name"],
    }],
    &[DialogSpec {
        name: "Rename Preset",
        when: "always",
        always: true,
        answered_by: &["name"],
    }],
    &[DialogSpec {
        name: "Delete Preset",
        when: "always",
        always: true,
        answered_by: &["preset"],
    }],
];

/// `plugins.show_presets_folder`'s parameter.
const SHOW_PRESETS_FOLDER_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "slot",
    kind: ParamKind::Int {
        min: 1,
        max: MAX_EXACT_ID,
    },
    required: false,
    help: "A plug-in slot of the front song, for its plug-in's folder (default: the folder of all your presets).",
}];

/// `mixer.remove_bus` (plan 8d Ruling 1).
const MIXER_REMOVE_BUS_PARAMS: &[ParamSpec] = &[mixer_id("strip", "The bus strip to remove.")];

/// The groups-vcas-transport plan's group and VCA commands, in its
/// table's order.
pub const GROUP_IDS: &[&str] = &[
    "mixer.new_group",
    "mixer.rename_group",
    "mixer.set_group_colour",
    "mixer.add_to_group",
    "mixer.remove_from_group",
    "mixer.set_group_links",
    "mixer.delete_group",
    "mixer.new_vca",
    "mixer.rename_vca",
    "mixer.set_vca_colour",
    "mixer.assign_vca",
    "mixer.unassign_vca",
    "mixer.set_vca",
    "mixer.delete_vca",
];

/// The mixer selection's group and VCA commands (mixer channel menu
/// slice, design point 5): Group, Ungroup, New VCA from Selection, Assign
/// to VCA and Remove from VCA. A key, the channel name menu and the
/// mixer bar run them on the selected strips; the channel and Co-Producer
/// name their strips.
pub const MIXER_SELECTION_COMMANDS: &[&str] = &[
    "mixer.new_group",
    "mixer.delete_group",
    "mixer.new_vca",
    "mixer.assign_vca",
    "mixer.unassign_vca",
];

/// The automation modes a VCA takes (groups-vcas-transport Ruling 6):
/// Write and Trim are not among them.
pub const VCA_MODE_NAMES: &[&str] = &["off", "read", "touch", "latch"];

/// The metronome's modes (groups-vcas-transport Ruling 19), as
/// `transport.set_click_mode` spells them.
pub const CLICK_MODES: &[&str] = &["play_and_record", "record_only"];

/// The metronome's level range in dB (`core_model`'s
/// `CLICK_LEVEL_MIN_DB` and `CLICK_LEVEL_MAX_DB`).
pub const CLICK_LEVEL_DB: (f64, f64) = (-60.0, 0.0);

/// `transport.set_click_level`.
const CLICK_LEVEL_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "level_db",
    kind: ParamKind::Text,
    required: true,
    help: "The click level in dB as text, such as \"-12\" (-60 to 0).",
}];

/// `transport.set_click_mode`.
const CLICK_MODE_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "mode",
    kind: ParamKind::Choice(CLICK_MODES),
    required: true,
    help: "When it clicks: play_and_record (every beat while playing) or record_only (only while recording, pre-roll included).",
}];

/// The colours a group takes (groups-vcas-transport Ruling 4): the eight
/// swatches, without `none`.
pub const GROUP_COLOURS: &[&str] = &[
    "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink",
];

const GROUP: ParamSpec = mixer_id("group", "The group (see state.get mixer).");

const GROUP_STRIPS: ParamSpec = ParamSpec {
    name: "strips",
    kind: ParamKind::Text,
    required: true,
    help: "1 to 64 strip IDs separated by commas, such as \"2,3\" (see state.get mixer).",
};

const GROUP_NAME: ParamSpec = ParamSpec {
    name: "name",
    kind: ParamKind::Text,
    required: true,
    help: "The group's name: 1 to 64 characters, no control characters.",
};

const GROUP_COLOUR: ParamSpec = ParamSpec {
    name: "colour",
    kind: ParamKind::Choice(GROUP_COLOURS),
    required: true,
    help: "red, orange, yellow, green, teal, blue, purple or pink.",
};

/// `mixer.new_group` (groups-vcas-transport Rulings 4 and 11).
const NEW_GROUP_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        required: false,
        help: "Its first members: 1 to 64 strip IDs separated by commas (default: none, an empty group).",
        ..GROUP_STRIPS
    },
    ParamSpec {
        required: false,
        help: "Its name, 1 to 64 characters (default \"Group N\", N one more than the groups).",
        ..GROUP_NAME
    },
    ParamSpec {
        required: false,
        help: "Its colour (default: the next swatch, in order, by the number of groups).",
        ..GROUP_COLOUR
    },
];

/// `mixer.rename_group`.
const RENAME_GROUP_PARAMS: &[ParamSpec] = &[GROUP, GROUP_NAME];

/// `mixer.set_group_colour`.
const GROUP_COLOUR_PARAMS: &[ParamSpec] = &[GROUP, GROUP_COLOUR];

/// `mixer.add_to_group` and `mixer.remove_from_group`.
const GROUP_STRIPS_PARAMS: &[ParamSpec] = &[GROUP, GROUP_STRIPS];

/// `mixer.set_group_links`.
const GROUP_LINKS_PARAMS: &[ParamSpec] = &[
    GROUP,
    ParamSpec {
        name: "mute",
        kind: ParamKind::Flag,
        required: false,
        help: "Link the members' mutes (true) or not (false). At least one of mute and solo is required.",
    },
    ParamSpec {
        name: "solo",
        kind: ParamKind::Flag,
        required: false,
        help: "Link the members' solos (true) or not (false).",
    },
];

/// `mixer.delete_group`.
const GROUP_ONLY_PARAMS: &[ParamSpec] = &[GROUP];

const VCA: ParamSpec = mixer_id("vca", "The VCA (see state.get mixer).");

const VCA_NAME: ParamSpec = ParamSpec {
    help: "The VCA's name: 1 to 64 characters, no control characters.",
    ..GROUP_NAME
};

/// `mixer.new_vca` (groups-vcas-transport Rulings 4 and 11).
const NEW_VCA_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        required: false,
        help: "Its first members: 1 to 64 strip IDs separated by commas (default: none, an empty VCA).",
        ..GROUP_STRIPS
    },
    ParamSpec {
        required: false,
        help: "Its name, 1 to 64 characters (default \"VCA N\", N one more than the VCAs).",
        ..GROUP_NAME
    },
    ParamSpec {
        required: false,
        help: "Its colour (default: the next swatch, in order, by the number of VCAs).",
        ..GROUP_COLOUR
    },
];

/// `mixer.rename_vca`.
const RENAME_VCA_PARAMS: &[ParamSpec] = &[VCA, VCA_NAME];

/// `mixer.set_vca_colour`.
const VCA_COLOUR_PARAMS: &[ParamSpec] = &[VCA, GROUP_COLOUR];

/// `mixer.assign_vca` and `mixer.unassign_vca`.
const VCA_STRIPS_PARAMS: &[ParamSpec] = &[VCA, GROUP_STRIPS];

/// `mixer.set_vca`: at least one of the four.
const SET_VCA_PARAMS: &[ParamSpec] = &[
    VCA,
    ParamSpec {
        name: "gain_db",
        kind: ParamKind::Text,
        required: false,
        help: "Its level in dB as text, such as \"-3\" (-144 is -inf, at most 12). At least one of gain_db, mute, solo and mode is required.",
    },
    ParamSpec {
        name: "mute",
        kind: ParamKind::Flag,
        required: false,
        help: "Mute its members (true) or not (false).",
    },
    ParamSpec {
        name: "solo",
        kind: ParamKind::Flag,
        required: false,
        help: "Solo its members (true) or not (false).",
    },
    ParamSpec {
        name: "mode",
        kind: ParamKind::Choice(VCA_MODE_NAMES),
        required: false,
        help: "Its automation mode: off, read, touch or latch.",
    },
];

/// `mixer.delete_vca`.
const VCA_ONLY_PARAMS: &[ParamSpec] = &[VCA];

/// The instrument of `track.set_instrument` and
/// `track.new_plugin_instrument`.
const INSTRUMENT_PLUGIN: ParamSpec = ParamSpec {
    name: "plugin",
    kind: ParamKind::Text,
    required: true,
    help: "built-in-synth, or clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID> of an installed instrument (see co_producer.plugins).",
};

/// `track.set_instrument` (stems import): a plan always names its target.
const SET_INSTRUMENT_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param(
        "lane",
        "The MIDI track, with no instrument or MIDI destination yet; it is muted.",
    ),
    INSTRUMENT_PLUGIN,
];

/// `track.new_plugin_instrument` (plan 8d Ruling 1).
const NEW_PLUGIN_INSTRUMENT_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    opt_id_param(
        "after",
        "The track to put the new one below (default: the selection's first track, else the end).",
    ),
    INSTRUMENT_PLUGIN,
];

/// Plan 8e Ruling 1's creative commands: automation writes. Note writing
/// has its own `midi.*` commands (gap slice), not listed here.
pub const CREATIVE_IDS: &[&str] = &[
    "automation.write",
    "automation.set_shape",
    "automation.thin",
];

/// The most points in one point list (plan 8e Ruling 1).
pub const MAX_POINTS: usize = 1024;

/// The longest point list, in bytes (plan 8e Ruling 1).
pub const LIST_TEXT_MAX: usize = 32_768;

/// The longest automation target text, as the app parses it.
const MAX_TARGET_TEXT: usize = 64;

/// A tick of plan 8e's commands: 0 to the largest tick a control call
/// takes.
const TICK_MAX: i64 = i64::MAX / 2;

/// Ruling 1's point list: entries `<tick>:<value>` separated by one or
/// more ASCII spaces; 0..=[`MAX_POINTS`] points in at most
/// [`LIST_TEXT_MAX`] bytes, ticks of ASCII digits in `start..=end` and
/// strictly rising, values as [`decimal`] spells them within ±1 000 000.
/// The values are in the target's own units, which the app checks.
pub fn point_list(text: &str, start: u64, end: u64) -> Result<Vec<(u64, f64)>, String> {
    if text.len() > LIST_TEXT_MAX {
        return Err(format!(
            "The point list is longer than {LIST_TEXT_MAX} bytes."
        ));
    }
    let mut points: Vec<(u64, f64)> = Vec::new();
    for (i, entry) in text.split(' ').filter(|e| !e.is_empty()).enumerate() {
        let n = i + 1;
        if n > MAX_POINTS {
            return Err(format!("The point list has more than {MAX_POINTS} points."));
        }
        let shape = || format!("Point {n} is not tick:value.");
        let (tick, value) = entry.split_once(':').ok_or_else(shape)?;
        if tick.is_empty() || !tick.bytes().all(|b| b.is_ascii_digit()) {
            return Err(shape());
        }
        let tick: u64 = tick.parse().map_err(|_| shape())?;
        let value = decimal(value, PARAM_VALUE.0, PARAM_VALUE.1).map_err(|_| shape())?;
        if !(start..=end).contains(&tick) {
            return Err(format!("Point {n} is outside start to end."));
        }
        if points.last().is_some_and(|(t, _)| tick <= *t) {
            return Err(format!("Point {n} is not after point {}.", n - 1));
        }
        points.push((tick, value));
    }
    Ok(points)
}

/// `automation.gesture`'s target grammar, the shape only (the app's
/// `parse_automation_target`): `fader:<strip>`, `pan:<strip>`,
/// `mute:<strip>`, `solo:<strip>`, `send:<strip>:<n>` (n from 1),
/// `param:<slot>:<param>` or `vca:<vca>` (a VCA's fader), IDs in ASCII
/// digits, at most 64 characters.
pub fn automation_target(text: &str) -> Result<(), String> {
    let refuse = || {
        "must be fader:<strip>, pan:<strip>, mute:<strip>, solo:<strip>, send:<strip>:<n> (n from 1), param:<slot>:<param> or vca:<vca>".to_string()
    };
    let number = |t: &str| -> Option<u64> {
        if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        t.parse().ok()
    };
    if text.len() > MAX_TARGET_TEXT {
        return Err(refuse());
    }
    let parts: Vec<&str> = text.split(':').collect();
    let ok = match parts.as_slice() {
        [kind, id] => {
            matches!(*kind, "fader" | "pan" | "mute" | "solo" | "vca") && number(id).is_some()
        }
        ["send", strip, n] => {
            number(strip).is_some()
                && number(n).is_some_and(|n| (1..=u64::from(u16::MAX) + 1).contains(&n))
        }
        ["param", slot, param] => number(slot).is_some() && number(param).is_some(),
        _ => false,
    };
    if ok { Ok(()) } else { Err(refuse()) }
}

/// Ruling 3's shape of a plug-in reference (plugin-suite Task 7 adds
/// `builtin:<id>`, a built-in effect; the app refuses one as an
/// instrument): `multi-q`, `clap:<id>`,
/// `au:<id>` or `vst3:<id>` with a non-empty rest (and `built-in-synth` when
/// `instrument`), at most [`PLUGIN_REF_MAX`] characters, with no control,
/// bidi or line-separator character. Resolving it is the app's.
pub fn plugin_ref(text: &str, instrument: bool) -> Result<(), String> {
    let named = text == "multi-q" || (instrument && text == "built-in-synth");
    let prefixed = ["clap:", "au:", "vst3:", "builtin:"]
        .iter()
        .any(|p| text.strip_prefix(p).is_some_and(|rest| !rest.is_empty()));
    if text.chars().count() > PLUGIN_REF_MAX || text.chars().any(crate::request::refused_in_name) {
        return Err(format!(
            "must be at most {PLUGIN_REF_MAX} characters with no control character"
        ));
    }
    if named || prefixed {
        return Ok(());
    }
    Err(if instrument {
        "must be built-in-synth, multi-q, clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID>".into()
    } else {
        "must be multi-q, builtin:<id>, clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID>".into()
    })
}

/// `ui.theme`'s parameter (plan 7b Ruling 11, R-UT).
const UI_THEME_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "theme",
    kind: ParamKind::ChoiceOrPrefixed {
        values: THEME_IDS,
        prefix: USER_THEME_PREFIX,
    },
    required: true,
    help: "A built-in theme, or a user theme's `user.` ID (see Settings › Appearance).",
}];

/// `ui.set_transport_bar`'s parameter (groups-vcas-transport Ruling 18).
const UI_TRANSPORT_BAR_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "items",
    kind: ParamKind::Text,
    required: true,
    help: "The bar's items in order, split by commas: cluster (exactly once), loop, click, replace_overdub, record_options, count_in, summary, bar, time, tempo, signature, position_field, edit_fields, punch_fields, dsp_load, device, faults, main_view, panes, space, separator, command:<command id>[:<label>]; bar, time and tempo take :small or :large; a label is 1 to 32 characters, its commas and percent signs written %2C and %25. At most 64.",
}];

/// `ui.pane`'s parameters (plan 7a Task 5).
const UI_PANE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "pane",
        kind: ParamKind::Choice(&["left", "bottom", "right"]),
        required: true,
        help: "The pane to set.",
    },
    ParamSpec {
        name: "view",
        kind: ParamKind::Choice(&[
            "strip",
            "sequences",
            "inspector",
            "piano_roll",
            "list",
            "strip_chart",
            "drum_grid",
            "step_editor",
            "audio_editor",
            "mixer",
            "controllers",
            "media_pool",
            "plugins",
            "markers",
        ]),
        required: false,
        help: "What the pane shows.",
    },
    ParamSpec {
        name: "shown",
        kind: ParamKind::Flag,
        required: false,
        help: "Show or hide the pane.",
    },
    ParamSpec {
        name: "size",
        kind: ParamKind::Int {
            min: 0,
            max: 10_000,
        },
        required: false,
        help: "The pane's width or height in points.",
    },
    ParamSpec {
        name: "main",
        kind: ParamKind::Choice(&["arrange", "mix"]),
        required: false,
        help: "The main view whose pane this is; absent is the current one.",
    },
];

/// The project rates and depths as the channel spells them (5a Ruling 16).
const RATES: &[&str] = &["44100", "48000", "88200", "96000", "176400", "192000"];
const DEPTHS: &[&str] = &["16", "24", "32f"];

const FORMAT_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "rate",
        kind: ParamKind::Choice(RATES),
        required: false,
        help: "Sample rate in Hz.",
    },
    ParamSpec {
        name: "depth",
        kind: ParamKind::Choice(DEPTHS),
        required: false,
        help: "Bit depth: 16, 24 or 32f (float).",
    },
];

const IMPORT_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "The audio file to import (answers the Open dialog).",
    },
    ParamSpec {
        name: "seq",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "Sequence to place a region in (without it, the file only enters the media pool).",
    },
    ParamSpec {
        name: "lane",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "Track for a mono or stereo file; without it, new tracks.",
    },
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: -(1 << 40),
            max: 1 << 40,
        },
        required: false,
        help: "Where the region starts (negative imports at 0).",
    },
];

/// `file.bounce` (plan 5f-2 Ruling 2): the Bounce dialog's answers.
const SAVE_LOG_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "path",
    kind: ParamKind::File,
    required: false,
    help: "The text file to write (answers the Save dialog); never over a file already there.",
}];

const BOUNCE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "source",
        kind: ParamKind::Choice(&["mix", "stems", "selection"]),
        required: false,
        help: "mix (default), stems (one file per strip in `strips`) or selection (the mix over the time selection).",
    },
    ParamSpec {
        name: "strips",
        kind: ParamKind::Text,
        required: false,
        help: "For stems: strip IDs, comma-separated (see state.get mixer).",
    },
    ParamSpec {
        name: "range",
        kind: ParamKind::Choice(&["song", "selection"]),
        required: false,
        help: "song (default) or selection (`start` and `end`, else the editor's time selection).",
    },
    ParamSpec {
        name: "start",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The selection's first tick (with `range: selection`).",
    },
    ParamSpec {
        name: "end",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The selection's end tick, exclusive (with `range: selection`).",
    },
    ParamSpec {
        name: "format",
        kind: ParamKind::Choice(&["wav", "aiff", "caf", "flac"]),
        required: false,
        help: "wav (default), aiff, caf or flac (16 or 24 bits).",
    },
    ParamSpec {
        name: "bits",
        kind: ParamKind::Choice(DEPTHS),
        required: false,
        help: "16, 24 or 32f (float); default the project's depth.",
    },
    ParamSpec {
        name: "rate",
        kind: ParamKind::Int {
            min: 8_000,
            max: 384_000,
        },
        required: false,
        help: "8000–384000; the project's rate by default.",
    },
    ParamSpec {
        name: "dither",
        kind: ParamKind::Flag,
        required: false,
        help: "TPDF dither at 16 and 24 bits; default on for 16 bits; float ignores it.",
    },
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "The mix file, or an existing folder for stems (answers the Bounce dialog); stems never replace: taken names are numbered.",
    },
    ParamSpec {
        name: "add_to_project",
        kind: ParamKind::Flag,
        required: false,
        help: "Also place the bounce on new tracks (default false; answers the Bounce dialog). It bounces as heard: a muted or solo-silenced strip, or one routed into a muted bus, is silent; files ignore mute and solo.",
    },
    ParamSpec {
        name: "replace",
        kind: ParamKind::Flag,
        required: false,
        help: "Replace an existing mix file (default false); the old file stays until the new one is complete.",
    },
    ParamSpec {
        name: "loudness",
        kind: ParamKind::Int { min: -40, max: -5 },
        required: false,
        help: "Normalize a mix's file to this loudness in LUFS (-14 suits streaming, -23 broadcast), by gain alone with its true peak at -1 dBTP or lower. Not for stems or the copy added to the project. The answer gives a mix's loudness either way.",
    },
];

/// `file.import_midi` (plan 6a Task 8): the Open dialog and the import options.
const IMPORT_MIDI_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "The MIDI file (SMF or MIDI Clip File; answers the Open dialog).",
    },
    ParamSpec {
        name: "new_project",
        kind: ParamKind::Flag,
        required: false,
        help: "Import into a new, empty project instead of this one (default false).",
    },
    ParamSpec {
        name: "seq",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The sequence (default: the one shown).",
    },
    ParamSpec {
        name: "lane",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "Drop onto this track (default: new tracks at the end).",
    },
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: -(1 << 40),
            max: 1 << 40,
        },
        required: false,
        help: "Where the file's start goes (negative is 0; default 0).",
    },
    ParamSpec {
        name: "channel_map",
        kind: ParamKind::Text,
        required: false,
        help: "Where each channel plays: JSON [{\"group\":0,\"channel\":9,\"dest\":3}]; dest null makes a new built-in synth. A pair not listed takes its suggestion.",
    },
    ParamSpec {
        name: "split_channels",
        kind: ParamKind::Flag,
        required: false,
        help: "Split tracks by channel (default: type 0 files only).",
    },
    ParamSpec {
        name: "mpe",
        kind: ParamKind::Flag,
        required: false,
        help: "Decode every track as MPE (default false).",
    },
    ParamSpec {
        name: "use_tempo",
        kind: ParamKind::Flag,
        required: false,
        help: "Use the file's tempo and meter (default false; always into a sequence without events).",
    },
];

/// `file.export_midi` (plan 6a Task 8): a Standard MIDI File.
const EXPORT_MIDI_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::Path("mid"),
        required: false,
        help: "The .mid file to write (answers the Save dialog; needed unless dry_run).",
    },
    ParamSpec {
        name: "replace",
        kind: ParamKind::Flag,
        required: false,
        help: "Replace an existing file (default false); the old file stays until the new one is complete.",
    },
    ParamSpec {
        name: "seq",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The sequence (default: the one shown).",
    },
    ParamSpec {
        name: "type",
        kind: ParamKind::Choice(&["0", "1"]),
        required: false,
        help: "0 (one track) or 1 (default).",
    },
    ParamSpec {
        name: "ppq",
        kind: ParamKind::Choice(&["480", "960", "15360"]),
        required: false,
        help: "Ticks per quarter note: 480, 960 (default) or 15360.",
    },
    ParamSpec {
        name: "lanes",
        kind: ParamKind::Text,
        required: false,
        help: "Track IDs, comma-separated (default: every track; see state.get sequence).",
    },
    ParamSpec {
        name: "mpe",
        kind: ParamKind::Flag,
        required: false,
        help: "Write per-note expression as MPE (default false).",
    },
    ParamSpec {
        name: "dry_run",
        kind: ParamKind::Flag,
        required: false,
        help: "Only check: answer what the export would do, write nothing.",
    },
];

/// `file.export_midi_clip` (plan 6a Task 8): MIDI Clip Files, one per track.
const EXPORT_MIDI_CLIP_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "A file for one track, an existing folder for several (answers the Save dialog; needed unless dry_run).",
    },
    ParamSpec {
        name: "replace",
        kind: ParamKind::Flag,
        required: false,
        help: "Replace an existing file (default false); the old file stays until the new one is complete.",
    },
    ParamSpec {
        name: "seq",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The sequence (default: the one shown).",
    },
    ParamSpec {
        name: "lanes",
        kind: ParamKind::Text,
        required: false,
        help: "Track IDs, comma-separated (default: every track; see state.get sequence).",
    },
    ParamSpec {
        name: "start",
        kind: ParamKind::Int {
            min: 0,
            max: 1 << 40,
        },
        required: false,
        help: "The range's first tick for every track (needs `end`; default: the pickup's start).",
    },
    ParamSpec {
        name: "end",
        kind: ParamKind::Int {
            min: 0,
            max: 1 << 40,
        },
        required: false,
        help: "The range's end tick, exclusive (default: the sequence's end).",
    },
    ParamSpec {
        name: "dry_run",
        kind: ParamKind::Flag,
        required: false,
        help: "Only check: answer what the export would do, write nothing.",
    },
];

/// `file.import_dawproject` (plan 6d Task 11): a DAWproject file as a new
/// project, or merged into the project it came from (plan 6e Task 9).
const IMPORT_DAWPROJECT_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::Path("dawproject"),
        required: false,
        help: "The .dawproject file to open as a new project (answers the Open dialog).",
    },
    ParamSpec {
        name: "mode",
        kind: ParamKind::Choice(&["new", "merge"]),
        required: false,
        help: "new: open the file as a new project; merge: merge it into the project it came from. Needed when the file came from VizDAW.",
    },
    ParamSpec {
        name: "project",
        kind: ParamKind::Path("vizdaw"),
        required: false,
        help: "For merge: the project the file came from, when it is not open (answers the Open dialog).",
    },
    ParamSpec {
        name: "snapshot",
        kind: ParamKind::Text,
        required: false,
        help: "For merge: the export the file came from (an export ID), when the file lost its own.",
    },
    ParamSpec {
        name: "preview",
        kind: ParamKind::Flag,
        required: false,
        help: "For merge: return the merge preview and change nothing.",
    },
];

/// `file.export_dawproject` (plan 6d Task 11): a DAWproject file.
const EXPORT_DAWPROJECT_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::Path("dawproject"),
        required: false,
        help: "The .dawproject file to write (answers the Save dialog; needed unless dry_run).",
    },
    ParamSpec {
        name: "replace",
        kind: ParamKind::Flag,
        required: false,
        help: "Replace an existing file (default false); the old file stays until the new one is complete.",
    },
    ParamSpec {
        name: "seq",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The sequence (default: the one shown).",
    },
    ParamSpec {
        name: "region_gain",
        kind: ParamKind::Choice(&["apply", "leave_out"]),
        required: false,
        help: "apply (default): region gain is applied to the exported audio; leave_out: it is left out.",
    },
    ParamSpec {
        name: "dry_run",
        kind: ParamKind::Flag,
        required: false,
        help: "Return what won't transfer; write nothing.",
    },
];

/// `file.import_aaf` (plan 6f Task 6): an AAF file as a new project, or
/// added to this one.
const IMPORT_AAF_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::Path("aaf"),
        required: false,
        help: "The .aaf file (answers the Open dialog).",
    },
    ParamSpec {
        name: "new_project",
        kind: ParamKind::Flag,
        required: false,
        help: "Open the file as a new project (default true); false adds its tracks to this project, timed by its tempo map. One undo step.",
    },
    ParamSpec {
        name: "midi_path",
        kind: ParamKind::Path("mid"),
        required: false,
        help: "The MIDI file with the tempo map and MIDI tracks (default: the one beside the AAF with its name).",
    },
    ParamSpec {
        name: "media_folder",
        kind: ParamKind::File,
        required: false,
        help: "A folder to look in, by file name, for audio the file cannot find.",
    },
    ParamSpec {
        name: "join_pairs",
        kind: ParamKind::Flag,
        required: false,
        help: "Join tracks named as left and right into stereo tracks (default true).",
    },
];

/// `file.import_stems`'s tempo range, in BPM: a tempo map's own.
const STEMS_TEMPO_BPM: (f64, f64) = (5.0, 999.0);

/// `file.import_stems`'s `tempo`, as [`decimal`] spells it; a refusal
/// follows the parameter's name.
pub fn stems_tempo(text: &str) -> Result<f64, String> {
    let (min, max) = STEMS_TEMPO_BPM;
    // `decimal`'s own example is negative.
    decimal(text, min, max)
        .map_err(|_| format!("must be a plain decimal from {min} to {max}, such as \"133.5\""))
}

/// `file.import_stems` (stems import, Task 10): a folder of stems as a new
/// project.
const IMPORT_STEMS_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "The folder of stems (answers the Open dialog).",
    },
    ParamSpec {
        name: "downbeat",
        kind: ParamKind::Int {
            min: 0,
            max: 100_000,
        },
        required: false,
        help: "The beat, from 0 at the start of the audio, to put on a bar line (default: the guess).",
    },
    ParamSpec {
        name: "tempo",
        kind: ParamKind::Text,
        required: false,
        help: "The tempo in BPM, when the MIDI files give none.",
    },
    ParamSpec {
        name: "leave_out",
        kind: ParamKind::Text,
        required: false,
        help: "Tracks to leave out, by name, comma-separated. A name may hold commas: the longest track name between commas is taken, so \"Guitar, Lead\" can be one track. For two tracks, name them in the other order.",
    },
];

/// `file.export_aaf` (plan 6f Task 6): an AAF export folder.
const EXPORT_AAF_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "The folder to put the \"<song> AAF\" folder in (answers the Save dialog; needed unless dry_run). An existing export folder is never replaced: the new one is numbered.",
    },
    ParamSpec {
        name: "seq",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The sequence (default: the one shown).",
    },
    ParamSpec {
        name: "embed",
        kind: ParamKind::Flag,
        required: false,
        help: "Embed the audio in the AAF file (default true); false writes it beside the file.",
    },
    ParamSpec {
        name: "depth",
        kind: ParamKind::Choice(&["16", "24"]),
        required: false,
        help: "The audio's bit depth (default 24).",
    },
    ParamSpec {
        name: "stereo",
        kind: ParamKind::Choice(&["mono_pairs", "stereo"]),
        required: false,
        help: "mono_pairs: a stereo track is two mono tracks; stereo: one stereo track.",
    },
    ParamSpec {
        name: "start_tc",
        kind: ParamKind::Choice(&["00:00:00:00", "01:00:00:00"]),
        required: false,
        help: "The timecode the sequence starts at (default 00:00:00:00).",
    },
    ParamSpec {
        name: "fps",
        kind: ParamKind::Choice(&["24", "25", "29.97df", "30"]),
        required: false,
        help: "The timecode frame rate (default 25).",
    },
    ParamSpec {
        name: "clip_gain",
        kind: ParamKind::Flag,
        required: false,
        help: "Write clip gain (default true).",
    },
    ParamSpec {
        name: "automation",
        kind: ParamKind::Flag,
        required: false,
        help: "Write fader and pan automation (default true).",
    },
    ParamSpec {
        name: "dry_run",
        kind: ParamKind::Flag,
        required: false,
        help: "Return what won't transfer; write nothing.",
    },
];

/// `file.export_for_daw` (plan 6b Task 3): an export folder for another DAW.
/// It never replaces anything: an existing folder's name gets " 2".
const FOR_DAW_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "The folder to put the export folder in (answers the Save dialog; needed unless dry_run). An existing export folder is never replaced: the new one is numbered.",
    },
    ParamSpec {
        name: "seq",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "The sequence (default: the one shown).",
    },
    ParamSpec {
        name: "strips",
        kind: ParamKind::Text,
        required: false,
        help: "Strip IDs whose stems are written, comma-separated, or none for MIDI files only (default: the usual strips).",
    },
    ParamSpec {
        name: "container",
        kind: ParamKind::Choice(&["wav", "aiff", "caf", "flac"]),
        required: false,
        help: "The stems' file type: wav (default), aiff, caf or flac (16 or 24 bits).",
    },
    ParamSpec {
        name: "depth",
        kind: ParamKind::Choice(&["16", "24", "32f"]),
        required: false,
        help: "The stems' bit depth: 16, 24 or 32f (default: the project's).",
    },
    ParamSpec {
        name: "rate",
        kind: ParamKind::Int {
            min: 8000,
            max: 384000,
        },
        required: false,
        help: "The stems' sample rate in Hz (default: the project's).",
    },
    ParamSpec {
        name: "dither",
        kind: ParamKind::Flag,
        required: false,
        help: "Dither the stems (default: on at 16 bits only, off at 24; 32f never dithers, whatever this says).",
    },
    ParamSpec {
        name: "add_to_project",
        kind: ParamKind::Flag,
        required: false,
        help: "Add the stems to this project as heard (default false); one undo step.",
    },
    ParamSpec {
        name: "dry_run",
        kind: ParamKind::Flag,
        required: false,
        help: "Only check: answer what the export would do, write nothing.",
    },
];

/// A media item by ID (plan 5b).
const MEDIA_ID: ParamSpec = ParamSpec {
    name: "media",
    kind: ParamKind::Int {
        min: 0,
        max: i64::MAX / 2,
    },
    required: false,
    help: "The media item (see state.get media).",
};

const RELINK_PARAMS: &[ParamSpec] = &[
    MEDIA_ID,
    ParamSpec {
        name: "path",
        kind: ParamKind::File,
        required: false,
        help: "The file to relink the item to (answers the Relink dialog).",
    },
];

const RENAME_PARAMS: &[ParamSpec] = &[
    MEDIA_ID,
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: false,
        help: "The item's new name (answers the Rename Media dialog).",
    },
];

const NORMALIZE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "peak_db",
        kind: ParamKind::Text,
        required: false,
        help: "The peak level in dBFS, -96 to 0, as text (\"-0.3\"); answers the Normalize dialog.",
    },
    ParamSpec {
        name: "events",
        kind: ParamKind::Text,
        required: false,
        help: "Audio region IDs, comma-separated: 1 to 64, each once (default: the selection); with them, give `peak_db` too.",
    },
];

/// `plugins.set_enabled` (gap slice Task 17, L3): a plug-in turned on or
/// off in every open song, as the Plugin Manager's switch does.
const PLUGINS_SET_ENABLED_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "plugin",
        kind: ParamKind::Text,
        required: true,
        help: "clap:<id>, au:<type/subtype/manufacturer> or vst3:<class ID> of an installed plug-in (see the Plugin Manager).",
    },
    ParamSpec {
        name: "on",
        kind: ParamKind::Flag,
        required: true,
        help: "Turn it on (true) or off (false).",
    },
];

/// The most events `selection.set` selects (gap slice Task 19, M1).
pub const SELECTION_EVENTS_MAX: usize = 256;

/// `selection.set` (gap slice Task 19, M1): what the window shows as
/// selected, so the composer sees what Co-Producer means. A read: no song
/// change and no undo step.
const SELECTION_SET_PARAMS: &[ParamSpec] = &[
    id_param(
        "seq",
        "The sequence; the window shows it (see state.get document).",
    ),
    ParamSpec {
        name: "lanes",
        kind: ParamKind::Text,
        required: false,
        help: "Track IDs of `seq` to select, comma-separated: 1 to 64, each once.",
    },
    ParamSpec {
        name: "start",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: false,
        help: "The selected range's first tick (15360 per quarter note); give `end` too.",
    },
    ParamSpec {
        name: "end",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: false,
        help: "The selected range's end tick, after `start`; give `start` too.",
    },
    ParamSpec {
        name: "events",
        kind: ParamKind::Text,
        required: false,
        help: "Event IDs in `seq` to select (notes, regions, controller points), comma-separated: 1 to 256, each once.",
    },
];

/// `sequence.show` (gap slice Task 19, M2): the sequence the window
/// shows. A read.
const SEQUENCE_SHOW_PARAMS: &[ParamSpec] = &[id_param(
    "seq",
    "The sequence to show (see state.get document).",
)];

/// `media.users` (gap slice Task 19, M6): the regions that use a media
/// item. A read.
const MEDIA_USERS_PARAMS: &[ParamSpec] =
    &[id_param("media", "The media item (see state.get media).")];

/// `plugins.rescan`'s scopes (gap slice Task 19, M5).
pub const RESCAN_SCOPES: &[&str] = &["all", "new"];

/// `plugins.rescan` (gap slice Task 19, M5): the Plugin Manager's scan;
/// it refreshes the plug-in list and changes no song.
const PLUGINS_RESCAN_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "scope",
    kind: ParamKind::Choice(RESCAN_SCOPES),
    required: true,
    help: "new: scan the plug-ins that are new or changed since the last scan; all: scan every plug-in again.",
}];

/// `text`, a comma-separated list of IDs (0 or more each), as
/// `selection.set` takes its `lanes` and `events`: 1 to `max`, each once.
/// Err is the reason.
pub fn id_text_list(text: &str, max: usize) -> Result<Vec<u64>, String> {
    let mut ids = Vec::new();
    for part in text.split(',') {
        if ids.len() == max {
            return Err(format!("give at most {max} IDs"));
        }
        let part = part.trim();
        let id = (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u64>().ok())
            .flatten()
            .filter(|i| *i <= MAX_EXACT_ID as u64);
        let Some(id) = id else {
            return Err(format!(
                "{:?} is not an ID: give 1 to {max} IDs, comma-separated",
                crate::protocol::truncate(part, 32)
            ));
        };
        if ids.contains(&id) {
            return Err(format!("ID {id} is given twice"));
        }
        ids.push(id);
    }
    Ok(ids)
}

/// `transport.set_overdub` (gap slice Task 17).
const SET_OVERDUB_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "on",
    kind: ParamKind::Flag,
    required: true,
    help: "Overdub (true) or replace (false) what the record range holds.",
}];

/// A tick of the layout's marks (gap slice Task 17).
const fn mark_tick(name: &'static str, help: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        kind: ParamKind::Int {
            min: -(1 << 40),
            max: 1 << 40,
        },
        required: true,
        help,
    }
}

/// `transport.set_punch` (gap slice Task 17).
const SET_PUNCH_PARAMS: &[ParamSpec] = &[
    mark_tick("start", "The punch-in tick, 15 360 per quarter note."),
    mark_tick("end", "The punch-out tick, after `start`."),
];

/// A locator's number (gap slice Task 17).
const LOCATOR_INDEX: ParamSpec = ParamSpec {
    name: "index",
    kind: ParamKind::Int { min: 0, max: 9 },
    required: true,
    help: "The locator, 0 to 9.",
};

/// `locator.set` (gap slice Task 17).
const LOCATOR_SET_PARAMS: &[ParamSpec] = &[
    LOCATOR_INDEX,
    mark_tick("tick", "Where it goes, 15 360 per quarter note."),
];

/// `locator.clear` (gap slice Task 17).
const LOCATOR_CLEAR_PARAMS: &[ParamSpec] = &[LOCATOR_INDEX];

/// `media.convert` (gap slice Task 17): one item by its ID, or every item
/// not in the project format.
const CONVERT_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "media",
    kind: ParamKind::Int {
        min: 0,
        max: i64::MAX / 2,
    },
    required: false,
    help: "The media item to convert, as a new file beside the original (see state.get media); default: every item not in the project format.",
}];

/// `region.open_external` (plan 5f-3 Ruling 5).
const EXTERNAL_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "app",
    kind: ParamKind::Path("app"),
    required: false,
    help: "The editor application (an absolute path to a .app); default: Settings > Editing (answers the Choose External Editor dialog).",
}];

/// An ID parameter (a sequence, a lane), required.
const fn id_param(name: &'static str, help: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: true,
        help,
    }
}

/// An optional id parameter (an integer of at least 0).
const fn opt_id_param(name: &'static str, help: &'static str) -> ParamSpec {
    ParamSpec {
        required: false,
        ..id_param(name, help)
    }
}

/// `region.crossfade` (plan 6c Task 5).
const CROSSFADE_PARAMS: &[ParamSpec] = &[
    opt_id_param(
        "seq",
        "The sequence of the later region's track (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    opt_id_param(
        "lane",
        "The later region's track (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    opt_id_param(
        "event",
        "The later region (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    ParamSpec {
        name: "length_ms",
        kind: ParamKind::Text,
        required: false,
        help: "Milliseconds, more than 0, as text (\"12.5\"); default: the whole overlap, at most Settings > Editing's default crossfade.",
    },
    ParamSpec {
        name: "shape",
        kind: ParamKind::Choice(&["linear", "equal_power", "exponential", "s_curve"]),
        required: false,
        help: "The crossfade's shape (default: equal_power).",
    },
];

/// `region.set_fade_shape` (plan release-fixes Task 7).
const SET_FADE_SHAPE_PARAMS: &[ParamSpec] = &[
    opt_id_param(
        "seq",
        "The sequence of the region's track (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    opt_id_param(
        "lane",
        "The region's track (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    opt_id_param(
        "event",
        "The region (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    ParamSpec {
        name: "fade",
        kind: ParamKind::Choice(&["in", "out"]),
        required: true,
        help: "The fade in or the fade out (a crossfaded start: use region.crossfade's shape).",
    },
    ParamSpec {
        name: "shape",
        kind: ParamKind::Choice(&["linear", "equal_power", "exponential", "s_curve"]),
        required: true,
        help: "The fade's new shape; its length is kept.",
    },
];

/// `region.remove_crossfade` (plan 6c Task 5).
const REMOVE_CROSSFADE_PARAMS: &[ParamSpec] = &[
    opt_id_param(
        "seq",
        "The sequence of the later region's track (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    opt_id_param(
        "lane",
        "The later region's track (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
    opt_id_param(
        "event",
        "The later region (give `seq`, `lane` and `event` together, or none: the selection).",
    ),
];

/// The quantize grids of `modify.quantize_notes` and their lengths in
/// ticks at 15 360 per quarter note (plan 8c Ruling 2).
pub const GRIDS: &[(&str, i64)] = &[
    ("1/4", 15360),
    ("1/8", 7680),
    ("1/16", 3840),
    ("1/32", 1920),
    ("1/8t", 5120),
    ("1/16t", 2560),
];

/// [`GRIDS`]' names, as `grid`'s choices (a test pins the two together).
const GRID_NAMES: &[&str] = &["1/4", "1/8", "1/16", "1/32", "1/8t", "1/16t"];

/// The latest tick a note chore or a marker takes.
pub(crate) const MAX_TICK: i64 = 1 << 40;

/// The loop range commands' sequence (slice s88 Task 10).
const LOOP_SEQ: ParamSpec = opt_id_param("seq", "The sequence (default: the shown one).");

/// `transport.clear_loop_range`.
const LOOP_SEQ_PARAMS: &[ParamSpec] = &[LOOP_SEQ];

/// `transport.set_loop_range`: the range's ends, `end` exclusive.
const SET_LOOP_RANGE_PARAMS: &[ParamSpec] = &[
    LOOP_SEQ,
    ParamSpec {
        name: "start",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: true,
        help: "In ticks.",
    },
    ParamSpec {
        name: "end",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: true,
        help: "In ticks.",
    },
];

/// Where Insert Tempo Change goes (slice s88 Task 10b).
const INSERT_TICK: ParamSpec = ParamSpec {
    name: "tick",
    kind: ParamKind::Int {
        min: 0,
        max: MAX_TICK,
    },
    required: false,
    help: "Where, in ticks (default: the playhead).",
};

/// `transport.insert_tempo` (slice s88 Task 10b): `bpm` is checked with
/// [`stems_tempo`].
const INSERT_TEMPO_PARAMS: &[ParamSpec] = &[
    LOOP_SEQ,
    INSERT_TICK,
    ParamSpec {
        name: "bpm",
        kind: ParamKind::Text,
        required: false,
        help: "The tempo in BPM, a plain decimal from 5 to 999 (default: the tempo there).",
    },
    ParamSpec {
        name: "shape",
        kind: ParamKind::Text,
        required: false,
        help: "Optional `shape` of the segment from the new point to the next: straight, hold (default), ease_in, ease_out or s_curve.",
    },
];

/// `transport.insert_meter` (slice s88 Task 10b): `meter` is checked with
/// [`crate::starter::meter_text`].
const INSERT_METER_PARAMS: &[ParamSpec] = &[
    LOOP_SEQ,
    ParamSpec {
        help: "In ticks; the change goes on the barline there, else the next one (default: the playhead).",
        ..INSERT_TICK
    },
    ParamSpec {
        name: "meter",
        kind: ParamKind::Text,
        required: false,
        help: "\"<beats>/<value>\", such as \"3/4\" (default: the meter there).",
    },
];

/// A required sequence ID (plan 8c Rulings 2 and 4). A song's first
/// sequence is 0, so 0 is allowed (plan 8c Task 2).
const CHORE_SEQ: ParamSpec = ParamSpec {
    name: "seq",
    kind: ParamKind::Int {
        min: 0,
        max: i64::MAX / 2,
    },
    required: true,
    help: "The sequence (see state.get document).",
};

/// The target parameters every note chore shares (plan 8c Ruling 2).
const NOTE_TARGET_PARAMS: [ParamSpec; 4] = [
    CHORE_SEQ,
    ParamSpec {
        name: "lanes",
        kind: ParamKind::Text,
        required: true,
        help: "Track IDs, comma-separated: 1 to 64, each once (see state.get document).",
    },
    ParamSpec {
        name: "start",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: false,
        help: "The range's first tick (give `start` and `end` together, or neither: the whole track).",
    },
    ParamSpec {
        name: "end",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: false,
        help: "The range's end tick, exclusive and after `start`.",
    },
];

/// `modify.quantize_notes` (plan 8c Ruling 2).
const QUANTIZE_NOTES_PARAMS: &[ParamSpec] = &[
    NOTE_TARGET_PARAMS[0],
    NOTE_TARGET_PARAMS[1],
    NOTE_TARGET_PARAMS[2],
    NOTE_TARGET_PARAMS[3],
    ParamSpec {
        name: "grid",
        kind: ParamKind::Choice(GRID_NAMES),
        required: true,
        help: "The grid: 1/4, 1/8, 1/16, 1/32, 1/8t or 1/16t.",
    },
    ParamSpec {
        name: "strength",
        kind: ParamKind::Int { min: 1, max: 100 },
        required: false,
        help: "How far each note moves toward the grid, in percent (default 100).",
    },
    ParamSpec {
        name: "groove",
        kind: ParamKind::Text,
        required: false,
        help: "A groove: 1 to 16 tick offsets, comma-separated (like \"0,20,0,-20\"); grid line k takes offset k modulo the count.",
    },
];

/// `modify.transpose_notes` (plan 8c Ruling 2).
const TRANSPOSE_NOTES_PARAMS: &[ParamSpec] = &[
    NOTE_TARGET_PARAMS[0],
    NOTE_TARGET_PARAMS[1],
    NOTE_TARGET_PARAMS[2],
    NOTE_TARGET_PARAMS[3],
    ParamSpec {
        name: "semitones",
        kind: ParamKind::Int { min: -48, max: 48 },
        required: true,
        help: "Semitones up (positive) or down (negative), -48 to 48, not 0.",
    },
];

/// `modify.velocity_notes` (plan 8c Ruling 2; gap slice Task 9 adds
/// `release`, `limit` and `compress`).
const VELOCITY_NOTES_PARAMS: &[ParamSpec] = &[
    NOTE_TARGET_PARAMS[0],
    NOTE_TARGET_PARAMS[1],
    NOTE_TARGET_PARAMS[2],
    NOTE_TARGET_PARAMS[3],
    ParamSpec {
        name: "op",
        kind: ParamKind::Choice(&["set", "add", "scale"]),
        required: false,
        help: "set: every velocity to `amount`; add: `amount` to each; scale: each to `amount` percent. Give `op` and `amount`, or `limit`, or `compress`.",
    },
    ParamSpec {
        name: "amount",
        kind: ParamKind::Int {
            min: -126,
            max: 400,
        },
        required: false,
        help: "set: 1 to 127; add: -126 to 126, not 0; scale: 10 to 400.",
    },
    ParamSpec {
        name: "release",
        kind: ParamKind::Flag,
        required: false,
        help: "true: change the release velocities instead of the attack velocities.",
    },
    ParamSpec {
        name: "limit",
        kind: ParamKind::Text,
        required: false,
        help: "Keep velocities inside \"min,max\" (1 to 127, min not above max), instead of `op` and `amount`.",
    },
    ParamSpec {
        name: "compress",
        kind: ParamKind::Text,
        required: false,
        help: "Squeeze velocities into \"low,high\" (1 to 127, low not above high), the softest to low and the loudest to high, instead of `op` and `amount`.",
    },
];

/// `modify.move_notes` (gap slice Task 9, H9).
const MODIFY_MOVE_NOTES_PARAMS: &[ParamSpec] = &[
    NOTE_TARGET_PARAMS[0],
    NOTE_TARGET_PARAMS[1],
    NOTE_TARGET_PARAMS[2],
    NOTE_TARGET_PARAMS[3],
    ParamSpec {
        name: "ticks",
        kind: ParamKind::Int {
            min: -MAX_TICK,
            max: MAX_TICK,
        },
        required: true,
        help: "Ticks later (positive) or earlier (negative), 15360 to a quarter note, not 0.",
    },
];

/// `modify.length_notes` (gap slice Task 9, H9).
const MODIFY_LENGTH_NOTES_PARAMS: &[ParamSpec] = &[
    NOTE_TARGET_PARAMS[0],
    NOTE_TARGET_PARAMS[1],
    NOTE_TARGET_PARAMS[2],
    NOTE_TARGET_PARAMS[3],
    ParamSpec {
        name: "op",
        kind: ParamKind::Choice(&["set", "add", "scale", "legato"]),
        required: true,
        help: "set: every length to `amount` ticks; add: `amount` ticks to each; scale: each to `amount` percent; legato: each note to the next one's start (no `amount`).",
    },
    ParamSpec {
        name: "amount",
        kind: ParamKind::Int {
            min: -MAX_TICK,
            max: MAX_TICK,
        },
        required: false,
        help: "set: 1 to the largest tick; add: ticks, not 0; scale: 10 to 400; legato: leave out.",
    },
];

/// `modify.humanize_notes` (gap slice Task 9, H9).
const MODIFY_HUMANIZE_NOTES_PARAMS: &[ParamSpec] = &[
    NOTE_TARGET_PARAMS[0],
    NOTE_TARGET_PARAMS[1],
    NOTE_TARGET_PARAMS[2],
    NOTE_TARGET_PARAMS[3],
    ParamSpec {
        name: "timing_ticks",
        kind: ParamKind::Int {
            min: 0,
            max: 15_360,
        },
        required: true,
        help: "The most each note's start may move, earlier or later, in ticks (0 keeps the starts).",
    },
    ParamSpec {
        name: "velocity",
        kind: ParamKind::Int { min: 0, max: 127 },
        required: true,
        help: "The most each note's velocity may change, up or down, 0 to 127 (0 keeps them).",
    },
    ParamSpec {
        name: "seed",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "A number that fixes the result: the same seed gives the same loosening (default 0).",
    },
];

/// `modify.thin_notes` (gap slice Task 9, H9): deletes notes.
const MODIFY_THIN_NOTES_PARAMS: &[ParamSpec] = &[
    NOTE_TARGET_PARAMS[0],
    NOTE_TARGET_PARAMS[1],
    NOTE_TARGET_PARAMS[2],
    NOTE_TARGET_PARAMS[3],
    ParamSpec {
        name: "keep_every",
        kind: ParamKind::Int { min: 2, max: 64 },
        required: false,
        help: "Keep one note in this many on each track, by start, and delete the rest (default 2).",
    },
];

/// A marker's 1-based place in its sequence, sorted by tick (plan 8c
/// Ruling 4).
const MARKER_INDEX: ParamSpec = ParamSpec {
    name: "index",
    kind: ParamKind::Int {
        min: 1,
        max: i64::MAX / 2,
    },
    required: true,
    help: "The marker, from 1 in tick order (see state.get document `markers`).",
};

/// A marker's name (plan 8c Ruling 4).
const MARKER_NAME: ParamSpec = ParamSpec {
    name: "name",
    kind: ParamKind::Text,
    required: true,
    help: "The marker's name: 1 to 64 characters.",
};

/// `marker.add` (plan 8c Ruling 4).
const MARKER_ADD_PARAMS: &[ParamSpec] = &[
    CHORE_SEQ,
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: true,
        help: "Where the marker goes, in ticks.",
    },
    MARKER_NAME,
];

/// `marker.rename` (plan 8c Ruling 4).
const MARKER_RENAME_PARAMS: &[ParamSpec] = &[CHORE_SEQ, MARKER_INDEX, MARKER_NAME];

/// `marker.remove` (plan 8c Ruling 4).
const MARKER_REMOVE_PARAMS: &[ParamSpec] = &[CHORE_SEQ, MARKER_INDEX];

/// A tempo point or meter entry by its place in its map (gap slice Task
/// 11): 0 is the first, at the start of the song.
const MAP_INDEX: ParamSpec = ParamSpec {
    name: "index",
    kind: ParamKind::Int {
        min: 0,
        max: i64::MAX / 2,
    },
    required: true,
    help: "The point, from 0 (the start of the song) in tick order (see read-back `tempo` or `meter`).",
};

/// `transport.set_tempo` (gap slice Task 11): at least one of `bpm`,
/// `tick` and `shape`, so a point can be re-shaped without restating its
/// tempo.
const SET_TEMPO_PARAMS: &[ParamSpec] = &[
    CHORE_SEQ,
    MAP_INDEX,
    ParamSpec {
        name: "bpm",
        kind: ParamKind::Text,
        required: false,
        help: "The tempo in BPM, a plain decimal from 5 to 999 (default: as it is).",
    },
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: false,
        help: "Where the point moves, in ticks (default: where it is). The first point stays at 0.",
    },
    ParamSpec {
        name: "shape",
        kind: ParamKind::Text,
        required: false,
        help: "The `shape` of the segment from the point to the next: straight, hold, ease_in, ease_out or s_curve (default: as it is).",
    },
];

/// `transport.set_tempo` with nothing to change.
pub const SET_TEMPO_NEEDS: &str = "give at least one of `bpm`, `tick` and `shape`";

/// `transport.set_meter` (gap slice Task 11).
const SET_METER_PARAMS: &[ParamSpec] = &[
    CHORE_SEQ,
    MAP_INDEX,
    ParamSpec {
        name: "meter",
        kind: ParamKind::Text,
        required: true,
        help: "\"<beats>/<value>\", such as \"3/4\".",
    },
];

/// `transport.remove_tempo` and `transport.remove_meter` (gap slice Task
/// 11): the first point stays.
const MAP_REMOVE_PARAMS: &[ParamSpec] = &[CHORE_SEQ, MAP_INDEX];

/// `marker.move` (gap slice Task 11).
const MARKER_MOVE_PARAMS: &[ParamSpec] = &[
    CHORE_SEQ,
    MARKER_INDEX,
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: true,
        help: "Where the marker moves, in ticks.",
    },
];

/// `track.new_*` (plan tracks Ruling 5).
const NEW_TRACK_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    opt_id_param(
        "after",
        "The track to put the new one below (default: the selection's first track, else the end).",
    ),
];

/// `track.duplicate` and `track.delete`.
const TRACK_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    opt_id_param("lane", "The track (default: the selection's first track)."),
];

/// A yes to Bounce in Place's question.
const WITHOUT_MISSING: ParamSpec = ParamSpec {
    name: "without_missing",
    kind: ParamKind::Flag,
    required: false,
    help: "Bounce even when a plug-in or an audio file is missing, without it (answers the dialog).",
};

const BOUNCE_IN_PLACE_DIALOGS: &[DialogSpec] = &[DialogSpec {
    name: "Bounce in Place",
    when: "a plug-in or an audio file that would be heard is missing",
    always: false,
    answered_by: &["without_missing"],
}];

/// `track.bounce_in_place`.
const TRACK_BOUNCE_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    opt_id_param("lane", "The track (default: the selected tracks)."),
    ParamSpec {
        name: "lanes",
        kind: ParamKind::Text,
        required: false,
        help: "Several tracks' IDs in place of `lane`, comma-separated: 1 to 64, each once.",
    },
    WITHOUT_MISSING,
];

/// `region.bounce_in_place`.
const REGION_BOUNCE_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    ParamSpec {
        name: "events",
        kind: ParamKind::Text,
        required: false,
        help: "The IDs of regions and references, on any tracks, comma-separated: 1 to 64, each once (default: the selected ones).",
    },
    WITHOUT_MISSING,
];

/// `drum.add_row` (gap slice Task 12): the menu form names nothing; Co-Producer
/// names the track.
const DRUM_ADD_ROW_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the grid's)."),
    opt_id_param("lane", "The drum track (default: the grid's)."),
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: false,
        help: "The row's name (default: the next free kit note's).",
    },
    ParamSpec {
        name: "pitch",
        kind: ParamKind::Int { min: 0, max: 127 },
        required: false,
        help: "The row's note, 0 to 127 (default: the next free kit note).",
    },
];

/// `drum.split_row` and `drum.remove_row` (gap slice Task 12).
const DRUM_ROW_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the grid's)."),
    opt_id_param("lane", "The drum track (default: the grid's)."),
    opt_id_param("row", "The row (default: the grid's selected row)."),
];

/// `drum.rename_row` (gap slice Task 12, M10).
const DRUM_RENAME_ROW_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The sequence."),
    id_param("lane", "The drum track."),
    id_param("row", "The row."),
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "The row's new name: not empty, no control or zero-width characters.",
    },
];

/// `drum.set_row_note`.
const DRUM_ROW_NOTE_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The sequence."),
    id_param("lane", "The drum track."),
    id_param("row", "The row."),
    ParamSpec {
        name: "pitch",
        kind: ParamKind::Int { min: 0, max: 127 },
        required: true,
        help: "The row's new note, 0 to 127. Its hits move with it.",
    },
];

/// `track.rename`.
const TRACK_RENAME_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    opt_id_param("lane", "The track (default: the selection's first track)."),
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: false,
        help: "The track's new name (answers the Rename Track dialog).",
    },
];

/// `track.choose_take` and `track.delete_take` (plan 5c-2 takes Ruling 6).
const TAKE_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    opt_id_param("lane", "The track (default: the selection's first track)."),
    id_param("take", "The take (see state.get `lanes` take_list)."),
];

/// `track.rename_take` (plan 5c-2 takes Ruling 6).
const TAKE_RENAME_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The sequence (default: the selected one)."),
    opt_id_param("lane", "The track (default: the selection's first track)."),
    id_param("take", "The take (see state.get `lanes` take_list)."),
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "The take's new name.",
    },
];

/// `record.set` (plan 5c Ruling 18): every option of the next Record.
const RECORD_SET_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "replace",
        kind: ParamKind::Flag,
        required: false,
        help: "Replace what the record range holds (true) or overdub it (false); sets transport.overdub.",
    },
    ParamSpec {
        name: "punch",
        kind: ParamKind::Flag,
        required: false,
        help: "Record only between the punch fields (sets transport.punch).",
    },
    ParamSpec {
        name: "loop",
        kind: ParamKind::Flag,
        required: false,
        help: "Loop recording over the transport loop (sets transport.loop).",
    },
    ParamSpec {
        name: "count_in",
        kind: ParamKind::Int { min: 0, max: 4 },
        required: false,
        help: "Bars of count-in: clicks before the transport rolls.",
    },
    ParamSpec {
        name: "pre_roll",
        kind: ParamKind::Int { min: 0, max: 8 },
        required: false,
        help: "Bars of pre-roll.",
    },
    ParamSpec {
        name: "passes_as_takes",
        kind: ParamKind::Flag,
        required: false,
        help: "MIDI loop passes become takes (audio always does).",
    },
];

const RECOVER_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "action",
    kind: ParamKind::Choice(&["import", "trash"]),
    required: true,
    help: "Import the recordings a crash left onto new tracks, or move them to the Trash.",
}];

const SET_INPUT_FX_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    ParamSpec {
        name: "chain",
        kind: ParamKind::Text,
        required: true,
        help: "The effect chain as JSON, first effect first: [{\"kind\": {\"transpose\": {\"semitones\": 12}}}, …]; [] clears it. A Euclidean rhythm is {\"kind\": {\"euclidean\": {\"steps\": 8, \"hits\": 3, \"rotation\": 0, \"rate\": {\"division\": 16}, \"gate\": 50, \"velocity\": 100, \"source\": {\"own\": {\"pitch\": 36}}}}}; the source is {\"held\": {\"order\": \"up\", \"latch\": false}} to play the held notes (velocity left out plays as played). Whether the chain acts on live input or on playback is lane.set_fx_acts_on.",
    },
];

const SET_FX_ACTS_ON_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    ParamSpec {
        name: "acts_on",
        kind: ParamKind::Choice(&["input", "playback"]),
        required: true,
        help: "What the track's MIDI effects act on: the live input, or the notes the track plays back.",
    },
];

/// `zone`, `members` and `bend_range` of `lane.set_mpe` and
/// `destination.set_mpe` (plan 5g-2 Task 7).
const MPE_ZONE_PARAM: ParamSpec = ParamSpec {
    name: "zone",
    kind: ParamKind::Choice(&["off", "lower", "upper"]),
    required: true,
    help: "Which end of the channels the MPE zone sits at (lower: manager on channel 1; upper: manager on channel 16), or off for no MPE.",
};
const MPE_MEMBERS_PARAM: ParamSpec = ParamSpec {
    name: "members",
    kind: ParamKind::Int { min: 1, max: 15 },
    required: false,
    help: "Member channels, 1 to 15 (default 15). Not with zone off.",
};
const MPE_BEND_PARAM: ParamSpec = ParamSpec {
    name: "bend_range",
    kind: ParamKind::Int { min: 1, max: 96 },
    required: false,
    help: "Member pitch-bend range in semitones, 1 to 96 (default 48). Not with zone off.",
};

/// `lane.set_mpe`.
const SET_MPE_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    MPE_ZONE_PARAM,
    MPE_MEMBERS_PARAM,
    MPE_BEND_PARAM,
];

/// `destination.set_mpe`.
const DEST_MPE_PARAMS: &[ParamSpec] = &[
    id_param(
        "dest",
        "The destination (an external MIDI endpoint or a plugin instrument).",
    ),
    MPE_ZONE_PARAM,
    MPE_MEMBERS_PARAM,
    MPE_BEND_PARAM,
];

const SET_INPUT_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    ParamSpec {
        name: "kind",
        kind: ParamKind::Choice(&["none", "audio", "midi"]),
        required: true,
        help: "What the track records: nothing, audio or MIDI.",
    },
    ParamSpec {
        name: "channel",
        kind: ParamKind::Int { min: 1, max: 256 },
        required: false,
        help: "Audio: the input channel, from 1 (default 1).",
    },
    ParamSpec {
        name: "stereo",
        kind: ParamKind::Flag,
        required: false,
        help: "Audio: the channel and the next as a pair.",
    },
    ParamSpec {
        name: "port",
        kind: ParamKind::Text,
        required: false,
        help: "MIDI: the source's name (absent: every source).",
    },
    ParamSpec {
        name: "midi_channel",
        kind: ParamKind::Int { min: 1, max: 16 },
        required: false,
        help: "MIDI: the channel 1–16 (absent: every channel).",
    },
    ParamSpec {
        name: "return_of",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "Audio: the external MIDI destination whose return the track records (Track Synth); absent: plain audio, which unlinks a track that recorded a synth's return.",
    },
];

/// `lane.track_synth` (plan 5c-2 Ruling 11).
const TRACK_SYNTH_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The MIDI track's sequence."),
    id_param("lane", "The MIDI track playing the external synth."),
    ParamSpec {
        name: "channel",
        kind: ParamKind::Int { min: 1, max: 256 },
        required: false,
        help: "The input channel the synth's output is wired to, from 1 (default 1).",
    },
    ParamSpec {
        name: "stereo",
        kind: ParamKind::Flag,
        required: false,
        help: "The channel and the next as a pair.",
    },
    ParamSpec {
        name: "arm_midi",
        kind: ParamKind::Flag,
        required: false,
        help: "Also arm the MIDI track to record the performance (default: disarm it, so its part plays and is never replaced).",
    },
    ParamSpec {
        name: "mute_after",
        kind: ParamKind::Flag,
        required: false,
        help: "Mute the MIDI track after the next recording, in the same undo step.",
    },
];

/// `destination.set_return_latency` (plan 5c-2 Ruling 11).
const RETURN_LATENCY_PARAMS: &[ParamSpec] = &[
    id_param("dest", "The external MIDI destination."),
    ParamSpec {
        name: "ms",
        kind: ParamKind::Text,
        required: true,
        help: "Its return latency in milliseconds, 0 to 500, as text (\"12.5\").",
    },
];

/// `destination.set_sound` (plan release-fixes Task 8).
const SET_SOUND_PARAMS: &[ParamSpec] = &[
    id_param("dest", "The Built-in Synth destination."),
    ParamSpec {
        name: "sound",
        kind: ParamKind::Choice(&["piano", "bass", "pad", "lead", "drums"]),
        required: true,
        help: "Its sound; every track that plays this Built-in Synth changes.",
    },
];

/// `destination.set_midi_mix` (plan 5g-1b Task 4).
const MIDI_MIX_PARAMS: &[ParamSpec] = &[
    id_param("dest", "The external MIDI destination."),
    ParamSpec {
        name: "volume",
        kind: ParamKind::IntOrNull { min: 0, max: 127 },
        required: false,
        help: "Volume (CC 7), 0 to 127, or null to send none. Absent keeps it.",
    },
    ParamSpec {
        name: "pan",
        kind: ParamKind::IntOrNull { min: 0, max: 127 },
        required: false,
        help: "Pan (CC 10), 0 to 127 (64 is the centre), or null to send none. Absent keeps it.",
    },
    ParamSpec {
        name: "mute",
        kind: ParamKind::Flag,
        required: false,
        help: "Mute the destination's notes. Absent keeps it. At least one of volume, pan and mute is required.",
    },
];

/// `audio.set` (plan 5d-1 Ruling 26): the app's audio settings.
const AUDIO_SET_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "software_monitoring",
        kind: ParamKind::Flag,
        required: false,
        help: "Play monitored inputs back through their strips (off: direct monitoring on the interface).",
    },
    ParamSpec {
        name: "buffer_frames",
        kind: ParamKind::Int { min: 32, max: 1024 },
        required: false,
        help: "The I/O buffer size: 32, 64, 128, 256, 512 or 1024 frames (refused while recording).",
    },
    ParamSpec {
        name: "input_device",
        kind: ParamKind::Text,
        required: false,
        help: "The input device's uid, or its name if no other device has that name.",
    },
    ParamSpec {
        name: "latency_trim",
        kind: ParamKind::Int {
            min: -192_000,
            max: 192_000,
        },
        required: false,
        help: "Frames added to where recorded audio lands, for a device that misreports its latency.",
    },
];

/// `destination.add_midi` (plan 5d-1 Ruling 26): New MIDI Destination.
const ADD_MIDI_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "The destination's name.",
    },
    ParamSpec {
        name: "port",
        kind: ParamKind::Text,
        required: true,
        help: "The MIDI destination it plays (its CoreMIDI name).",
    },
    ParamSpec {
        name: "channel",
        kind: ParamKind::Int { min: 1, max: 16 },
        required: false,
        help: "The MIDI channel, 1 to 16 (default 1).",
    },
];

/// `destination.edit_midi` (small-fixes Task 4): the destination
/// editor's name, port and channel, all required.
const EDIT_MIDI_PARAMS: &[ParamSpec] = &[
    id_param("dest", "The external MIDI destination."),
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "Its name, 1 to 255 characters (edge spaces are trimmed).",
    },
    ParamSpec {
        name: "port",
        kind: ParamKind::Text,
        required: true,
        help: "The MIDI destination it plays (its CoreMIDI name), or the one it plays now even when offline.",
    },
    ParamSpec {
        name: "channel",
        kind: ParamKind::Int { min: 1, max: 16 },
        required: true,
        help: "The MIDI channel, 1 to 16.",
    },
];

/// `automation.set_mode` (plan 5e-1 Ruling 17).
const AUTOMATION_MODE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "strips",
        kind: ParamKind::Text,
        required: true,
        help: "`all`, or strip IDs separated by commas (see `state.get automation`).",
    },
    ParamSpec {
        name: "mode",
        kind: ParamKind::Choice(&["off", "read", "touch", "latch", "write", "trim"]),
        required: true,
        help: "off, read, touch, latch, write or trim.",
    },
];

/// `automation.gesture` (plan 5e-1 Rulings 17, 20, 26).
const AUTOMATION_GESTURE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "target",
        kind: ParamKind::Text,
        required: true,
        help: "`fader:<strip>`, `pan:<strip>`, `mute:<strip>`, `solo:<strip>`, `send:<strip>:<n>` (n from 1), `param:<slot>:<param>` or `vca:<vca>`.",
    },
    ParamSpec {
        name: "phase",
        kind: ParamKind::Choice(&["touch", "value", "release"]),
        required: true,
        help: "touch, value or release.",
    },
    ParamSpec {
        name: "value",
        kind: ParamKind::Text,
        required: false,
        help: "The normalised value 0–1 as text (\"0.5\"); needed for value, optional for touch.",
    },
    ALONE,
];

/// A surface's ID (plan 5f-1 Ruling 4; `state.get surfaces` lists them).
const SURFACE_ID: ParamSpec = ParamSpec {
    name: "surface",
    kind: ParamKind::Int {
        min: 0,
        max: u32::MAX as i64,
    },
    required: true,
    help: "The surface's ID (see `state.get surfaces`).",
};

/// `surface.add` (plan 5f-1 Task 9).
const SURFACE_ADD_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "type",
        kind: ParamKind::Choice(&["mcu", "mcu_xt", "hui", "kontrol_mk3"]),
        required: true,
        help: "mcu, mcu_xt, hui or kontrol_mk3 (a host-integration keyboard's DAW port).",
    },
    ParamSpec {
        name: "input",
        kind: ParamKind::Text,
        required: true,
        help: "The MIDI source it is heard on (its CoreMIDI name).",
    },
    ParamSpec {
        name: "output",
        kind: ParamKind::Text,
        required: true,
        help: "The MIDI destination it is sent to (its CoreMIDI name).",
    },
    ParamSpec {
        name: "position",
        kind: ParamKind::Int { min: 0, max: 3 },
        required: false,
        help: "Its place in the MCU bank group, 0 to 3 (default: the first free).",
    },
];

/// `surface.remove` (plan 5f-1 Task 9).
const SURFACE_ID_PARAMS: &[ParamSpec] = &[SURFACE_ID];

/// `surface.inject` (plan 5f-1 Task 9).
const SURFACE_INJECT_PARAMS: &[ParamSpec] = &[
    SURFACE_ID,
    ParamSpec {
        name: "bytes",
        kind: ParamKind::Text,
        required: true,
        help: "What the surface sends, as hex bytes, e.g. \"90 68 7f\" (at most 1024).",
    },
];

/// `surface.learn` and `surface.unlearn` (plan 5f-1 Ruling 16): exactly
/// one of `target` and `command` (the app checks it).
const SURFACE_LEARN_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "target",
        kind: ParamKind::Text,
        required: false,
        help: "An automatable control, spelt as `automation.gesture` spells it (`fader:<strip>`, `pan:<strip>`, …).",
    },
    ParamSpec {
        name: "command",
        kind: ParamKind::Text,
        required: false,
        help: "A key-bindable registry command ID.",
    },
];

/// `destination.measure_return` (plan 5c-2 Ruling 11).
const MEASURE_RETURN_PARAMS: &[ParamSpec] = &[id_param(
    "dest",
    "The external MIDI destination to measure (a track must record its return: Track Synth). Blocks for about 3 s (at most 10 s) with the transport stopped.",
)];

const SET_MONITOR_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    ParamSpec {
        name: "mode",
        kind: ParamKind::Choice(&["auto", "input", "off"]),
        required: true,
        help: "When the track's input is heard: auto (armed, stopped or recording in range), input (always) or off.",
    },
];

/// `lane.set_output` (plan release-fixes Task 6).
const SET_OUTPUT_PARAMS: &[ParamSpec] = &[
    opt_id_param("seq", "The track's sequence (default: the shown one)."),
    opt_id_param(
        "lane",
        "The audio track (default: the selection's first track).",
    ),
    ParamSpec {
        name: "output",
        kind: ParamKind::IntOrNull {
            min: 0,
            max: i64::MAX / 2,
        },
        required: true,
        help: "The output path's id (state.get mixer), or null for no output.",
    },
];

/// `track.set_flags` (gap slice Task 6, H1): no `arm`.
const TRACK_FLAGS_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    ParamSpec {
        name: "mute",
        kind: ParamKind::Flag,
        required: false,
        help: "Mute (true) or unmute (false) the track. At least one flag is required.",
    },
    ParamSpec {
        name: "solo",
        kind: ParamKind::Flag,
        required: false,
        help: "Solo (true) or unsolo (false) the track. At least one flag is required.",
    },
    ParamSpec {
        name: "hidden",
        kind: ParamKind::Flag,
        required: false,
        help: "Hide (true) or show (false) the track. A hidden track still plays.",
    },
    ParamSpec {
        name: "locked",
        kind: ParamKind::Flag,
        required: false,
        help: "Lock (true) or unlock (false) the track: what is on a locked track cannot be changed. Unlocking always asks the user.",
    },
];

/// `mixer.rename_strip` (gap slice Task 6, H6).
const RENAME_STRIP_PARAMS: &[ParamSpec] = &[
    // From 0, so the master (strip 0) gets the app's own refusal.
    ParamSpec {
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        help: "The strip (see state.get mixer); not the master.",
        ..STRIP_PARAM
    },
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "The strip's new name (not the master's).",
    },
];

/// `lane.set_destination` (gap slice Task 6, M7).
const SET_DESTINATION_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The MIDI or instrument track."),
    ParamSpec {
        name: "destination",
        kind: ParamKind::IntOrNull {
            min: 0,
            max: i64::MAX / 2,
        },
        required: true,
        help: "The MIDI destination's id (state.get document), or null for none.",
    },
];

/// The play quantize grids `lane.set_play_quantize` takes: off, then
/// [`GRIDS`]' names.
const PLAY_QUANTIZE_NAMES: &[&str] = &["off", "1/4", "1/8", "1/16", "1/32", "1/8t", "1/16t"];

/// `lane.set_play_quantize` (gap slice Task 6, M10).
const SET_PLAY_QUANTIZE_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    ParamSpec {
        name: "grid",
        kind: ParamKind::Choice(PLAY_QUANTIZE_NAMES),
        required: true,
        help: "The grid the track's notes play on, at full strength (the notes stay where they are); off plays them as written.",
    },
];

/// The furthest a play shift moves a track: a quarter note either way.
pub const PLAY_SHIFT_MAX: i64 = 15_360;

/// `lane.set_play_shift` (gap slice Task 6, M10).
const SET_PLAY_SHIFT_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The track."),
    ParamSpec {
        name: "ticks",
        kind: ParamKind::Int {
            min: -PLAY_SHIFT_MAX,
            max: PLAY_SHIFT_MAX,
        },
        required: true,
        help: "How far the track plays early (negative) or late, in ticks (15360 per quarter note), -15360 to 15360.",
    },
];

/// The region a region edit names (gap slice Task 7, H2; MIDI regions
/// Task 17 widens it to MIDI regions): its track and sequence are found
/// from it.
const REGION_EVENT: ParamSpec = id_param(
    "event",
    "A MIDI or audio region's event id (state.get regions); its track and sequence are found from it.",
);

/// The audio region the audio-only edits name (`region.set_gain` and
/// `region.set_fades`).
const AUDIO_REGION_EVENT: ParamSpec = id_param(
    "event",
    "The audio region's event id (state.get regions); its track and sequence are found from it.",
);

/// The longest fade `region.set_fades` takes: ten minutes.
pub const FADE_MS_MAX: i64 = 600_000;

/// `region.set_gain` (gap slice Task 7, H2).
const REGION_GAIN_PARAMS: &[ParamSpec] = &[
    AUDIO_REGION_EVENT,
    ParamSpec {
        name: "gain_db",
        kind: ParamKind::Text,
        required: true,
        help: "The region's gain in dB as text, -144 (silent) to 12, such as \"-3\", or \"-inf\".",
    },
];

/// `region.rename` (gap slice Task 7, H2).
const REGION_RENAME_PARAMS: &[ParamSpec] = &[
    REGION_EVENT,
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "The region's new name; empty clears it, so it shows its media's (audio) or its track's (MIDI) name.",
    },
];

/// `edit.repeat`: the copies of the selection.
const EDIT_REPEAT_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "count",
    kind: ParamKind::Int { min: 1, max: 99 },
    required: false,
    help: "How many copies to put after the selection, one after another (answers the Repeat dialog).",
}];

/// `edit.rename_region`: the selected region's.
const EDIT_RENAME_REGION_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "name",
    kind: ParamKind::Text,
    required: false,
    help: "The selected region's new name (answers the Rename Region dialog); empty clears it.",
}];

/// `region.move` (gap slice Task 7, H2).
const REGION_MOVE_PARAMS: &[ParamSpec] = &[
    REGION_EVENT,
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: true,
        help: "Where the region starts, in ticks (15360 per quarter note).",
    },
    opt_id_param(
        "lane",
        "A track of the region's kind (audio for an audio region, MIDI or instrument for a MIDI region) in the same sequence to move it to; none keeps its track. A MIDI region takes its notes with it.",
    ),
];

/// `region.copy`: [`REGION_MOVE_PARAMS`], for a copy.
const REGION_COPY_PARAMS: &[ParamSpec] = &[
    REGION_EVENT,
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: true,
        help: "Where the copy starts, in ticks (15360 per quarter note).",
    },
    opt_id_param(
        "lane",
        "A track of the region's kind (audio for an audio region, MIDI or instrument for a MIDI region) in the same sequence to put the copy on; none puts it on the region's own track. A MIDI region's copy has copies of its notes.",
    ),
];

/// `region.trim` (gap slice Task 7, H2): frames for an audio region;
/// MIDI regions Task 17 adds ticks for a MIDI region. The translator
/// refuses a pair that does not match the region's kind.
const REGION_TRIM_PARAMS: &[ParamSpec] = &[
    REGION_EVENT,
    ParamSpec {
        name: "start_frames",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "An audio region: where in its media it starts playing, in frames from the media's start (with length_frames).",
    },
    ParamSpec {
        name: "length_frames",
        kind: ParamKind::Int {
            min: 1,
            max: i64::MAX / 2,
        },
        required: false,
        help: "An audio region: how many frames of its media it plays (at least 1, within the media; with start_frames).",
    },
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: false,
        help: "A MIDI region: where it starts, in ticks (15360 per quarter note; with length_ticks). Its notes stay where they are; those outside are hidden, not deleted. Making it longer again does not bring them back: what an edge hid or cut is removed when that edge moves out (undo restores it).",
    },
    ParamSpec {
        name: "length_ticks",
        kind: ParamKind::Int {
            min: 1,
            max: i64::MAX / 2,
        },
        required: false,
        help: "A MIDI region: its length in ticks (at least 1; with tick).",
    },
];

/// `region.split` (gap slice Task 7, H2).
const REGION_SPLIT_PARAMS: &[ParamSpec] = &[
    REGION_EVENT,
    ParamSpec {
        name: "tick",
        kind: ParamKind::Int {
            min: 0,
            max: i64::MAX / 2,
        },
        required: true,
        help: "Where to split, in ticks (15360 per quarter note), strictly inside the region.",
    },
];

/// `region.delete` (gap slice Task 7, H2): a MIDI region goes with every
/// note it holds, hidden ones too.
const REGION_DELETE_PARAMS: &[ParamSpec] = &[REGION_EVENT];

/// `region.mute` (MIDI regions Task 17): either kind.
const REGION_MUTE_PARAMS: &[ParamSpec] = &[
    REGION_EVENT,
    ParamSpec {
        name: "mute",
        kind: ParamKind::Flag,
        required: true,
        help: "Whether the region is muted (its notes keep their own mute).",
    },
];

/// `region.loop`'s choices, in the region menu's order (MIDI regions Task
/// 18): off, 2 to 16 times, or until the next region.
pub const REGION_LOOPS: &[&str] = &[
    "off",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "10",
    "11",
    "12",
    "13",
    "14",
    "15",
    "16",
    "until_next",
];

/// `region.loop` (MIDI regions Task 18): a MIDI region only.
const REGION_LOOP_PARAMS: &[ParamSpec] = &[
    REGION_EVENT,
    ParamSpec {
        name: "loop",
        kind: ParamKind::Choice(REGION_LOOPS),
        required: true,
        help: "How a MIDI region repeats: off plays it once, 2 to 16 that many times, until_next until the next region on its track (else its track's or the song's end). An audio region is refused.",
    },
];

/// The most regions `region.join` joins at once.
pub const REGION_JOIN_MAX: usize = 64;

/// `region.join` (MIDI regions Task 19): MIDI regions on one track.
const REGION_JOIN_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "events",
    kind: ParamKind::Text,
    required: true,
    help: "MIDI region event ids (state.get regions), comma-separated: 2 to 64, each once, all on one track and take and none looped. They become one region, the earliest, from the earliest start to the latest end, and play as they did: notes a trim hid stay silent. Regions between them that are not named stay as they are.",
}];

/// The most bars `region.create` makes one region.
pub const REGION_CREATE_MAX_BARS: i64 = 64;

/// The last bar `region.create` starts a region at.
pub const REGION_CREATE_MAX_BAR: i64 = 99_999;

/// `region.create` (MIDI regions Task 17): an empty MIDI region.
const REGION_CREATE_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The track's sequence."),
    id_param("lane", "The MIDI or instrument track."),
    ParamSpec {
        name: "bar",
        kind: ParamKind::Int {
            min: 1,
            max: REGION_CREATE_MAX_BAR,
        },
        required: true,
        help: "The bar the region starts at (1 is the first).",
    },
    ParamSpec {
        name: "bars",
        kind: ParamKind::Int {
            min: 1,
            max: REGION_CREATE_MAX_BARS,
        },
        required: false,
        help: "How many bars long it is, 1 to 64 (default 1).",
    },
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: false,
        help: "The region's name; none shows its track's name.",
    },
];

/// `region.set_fades` (gap slice Task 7, H2): the shapes stay.
const REGION_FADES_PARAMS: &[ParamSpec] = &[
    AUDIO_REGION_EVENT,
    ParamSpec {
        name: "fade_in_ms",
        kind: ParamKind::Int {
            min: 0,
            max: FADE_MS_MAX,
        },
        required: false,
        help: "The fade in's length in milliseconds. At least one of fade_in_ms and fade_out_ms is required; together they fit the region.",
    },
    ParamSpec {
        name: "fade_out_ms",
        kind: ParamKind::Int {
            min: 0,
            max: FADE_MS_MAX,
        },
        required: false,
        help: "The fade out's length in milliseconds. At least one of fade_in_ms and fade_out_ms is required; together they fit the region.",
    },
];

/// The most notes `midi.write_notes` and the most points
/// `midi.write_controller` take in one call (gap slice Task 8, H3).
pub const MAX_NOTES: usize = 4096;

/// The longest note list or controller point list, in bytes (gap slice
/// Task 8): room for [`MAX_NOTES`] entries.
pub const NOTE_TEXT_MAX: usize = 131_072;

/// The track a MIDI write names (gap slice Task 8, H3). Optional in the
/// registry so a plan without it is refused naming both `seq` and `lane`
/// (`co_producer::TARGETS`); every MIDI write needs it.
const MIDI_SEQ: ParamSpec = opt_id_param("seq", "The track's sequence (required).");
const MIDI_LANE: ParamSpec = opt_id_param(
    "lane",
    "The MIDI or instrument track (required); its active take is written.",
);

/// A note range's first tick (gap slice Task 8, H3).
const NOTE_START: ParamSpec = ParamSpec {
    name: "start",
    kind: ParamKind::Int {
        min: 0,
        max: MAX_TICK,
    },
    required: true,
    help: "The range's first tick (15360 per quarter note): notes that start at or after it.",
};

/// A note range's end tick (gap slice Task 8, H3).
const NOTE_END: ParamSpec = ParamSpec {
    name: "end",
    kind: ParamKind::Int {
        min: 0,
        max: MAX_TICK,
    },
    required: true,
    help: "The range's end tick, exclusive and after `start`: notes that start before it.",
};

/// A note range's pitches (gap slice Task 8, H3).
const NOTE_PITCHES: ParamSpec = ParamSpec {
    name: "pitches",
    kind: ParamKind::Text,
    required: false,
    help: "Only notes of these note numbers, comma-separated, such as \"60,62\" (default: every pitch).",
};

/// `midi.write_notes` (gap slice Task 8, H3).
const WRITE_NOTES_PARAMS: &[ParamSpec] = &[
    MIDI_SEQ,
    MIDI_LANE,
    ParamSpec {
        name: "notes",
        kind: ParamKind::Text,
        required: true,
        help: "The notes to add, tick:pitch:length:velocity separated by semicolons, such as \"0:60:7680:100;7680:64:7680:90\": tick from 0, pitch 0-127, length at least 1 tick, velocity 1-127; at most 4096 notes.",
    },
];

/// `midi.delete_notes` (gap slice Task 8, H3).
const DELETE_NOTES_PARAMS: &[ParamSpec] =
    &[MIDI_SEQ, MIDI_LANE, NOTE_START, NOTE_END, NOTE_PITCHES];

/// `midi.move_notes` (gap slice Task 8, H3).
const MOVE_NOTES_PARAMS: &[ParamSpec] = &[
    MIDI_SEQ,
    MIDI_LANE,
    NOTE_START,
    NOTE_END,
    ParamSpec {
        name: "ticks",
        kind: ParamKind::Int {
            min: -MAX_TICK,
            max: MAX_TICK,
        },
        required: true,
        help: "How far to move the notes, in ticks (negative: earlier); no note may move before 0.",
    },
    ParamSpec {
        name: "semitones",
        kind: ParamKind::Int { min: -48, max: 48 },
        required: false,
        help: "Semitones up (positive) or down, -48 to 48 (default 0); pitches stop at 0 and 127.",
    },
    NOTE_PITCHES,
];

/// `midi.set_notes` (gap slice Task 8, H3).
const SET_NOTES_PARAMS: &[ParamSpec] = &[
    MIDI_SEQ,
    MIDI_LANE,
    NOTE_START,
    NOTE_END,
    NOTE_PITCHES,
    ParamSpec {
        name: "length",
        kind: ParamKind::Int {
            min: 1,
            max: MAX_TICK,
        },
        required: false,
        help: "Every note's length in ticks. At least one of length, velocity, mute and channel is required.",
    },
    ParamSpec {
        name: "velocity",
        kind: ParamKind::Int { min: 1, max: 127 },
        required: false,
        help: "Every note's velocity, 1-127.",
    },
    ParamSpec {
        name: "mute",
        kind: ParamKind::Flag,
        required: false,
        help: "Mute (true) or unmute (false) the notes.",
    },
    ParamSpec {
        name: "channel",
        kind: ParamKind::Int { min: 1, max: 16 },
        required: false,
        help: "The MIDI channel the notes play on, 1-16.",
    },
];

/// `midi.write_controller`'s kinds (gap slice Task 8, H3).
pub const CONTROLLER_KINDS: &[&str] = &["cc", "bend", "pressure", "program"];

/// `midi.write_controller` (gap slice Task 8, H3).
const WRITE_CONTROLLER_PARAMS: &[ParamSpec] = &[
    MIDI_SEQ,
    MIDI_LANE,
    ParamSpec {
        name: "kind",
        kind: ParamKind::Choice(CONTROLLER_KINDS),
        required: true,
        help: "cc (a control change), bend (pitch bend), pressure (channel pressure) or program (program change).",
    },
    ParamSpec {
        name: "number",
        kind: ParamKind::Int { min: 0, max: 127 },
        required: false,
        help: "The controller number, 0-127: required for cc, not given for the other kinds.",
    },
    ParamSpec {
        name: "channel",
        kind: ParamKind::Int { min: 1, max: 16 },
        required: false,
        help: "The MIDI channel, 1-16, as midi.notes reads it: the points go on it, and only its points of the kind are replaced. Leave it out to write on the track's channel and replace the kind's points on every channel.",
    },
    ParamSpec {
        name: "points",
        kind: ParamKind::Text,
        required: true,
        help: "tick:value points separated by semicolons, ticks rising, such as \"0:0;7680:127\": values 0-127 (bend -8192 to 8191, 0 the centre); at most 4096. The kind's points already between the first and last tick are replaced.",
    },
];

/// The templates `sequence.new` takes (gap slice Task 10, H4).
pub const SEQUENCE_TEMPLATES: &[&str] = &["empty", "drum_kit", "same_tracks"];

/// `sequence.new` (gap slice Task 10, H4).
const SEQUENCE_NEW_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "The new sequence's name.",
    },
    ParamSpec {
        name: "template",
        kind: ParamKind::Choice(SEQUENCE_TEMPLATES),
        required: true,
        help: "empty (no tracks), drum_kit (one drum track with General MIDI rows) or same_tracks (the tracks, tempo and meter of `from`, without their notes and regions).",
    },
    opt_id_param(
        "from",
        "The sequence whose tracks same_tracks copies (required for same_tracks, not given otherwise).",
    ),
];

/// `sequence.duplicate` (gap slice Task 10, H4).
const SEQUENCE_DUPLICATE_PARAMS: &[ParamSpec] = &[id_param(
    "seq",
    "The sequence to copy, with everything on it.",
)];

/// `sequence.rename` (gap slice Task 10, H4).
const SEQUENCE_RENAME_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The sequence."),
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        help: "The sequence's new name.",
    },
];

/// `sequence.delete` (gap slice Task 10, H4).
const SEQUENCE_DELETE_PARAMS: &[ParamSpec] = &[id_param(
    "seq",
    "The sequence; every reference to it goes too. Not the song's last sequence.",
)];

/// `sequence.set_comment` (gap slice Task 10, L7).
const SEQUENCE_COMMENT_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The sequence."),
    ParamSpec {
        name: "text",
        kind: ParamKind::Text,
        required: true,
        help: "The sequence's comment; empty clears it.",
    },
];

/// `sequence.set_key_slot` (gap slice Task 10, L7): the Key Slot
/// sheet's fields.
const SEQUENCE_KEY_SLOT_PARAMS: &[ParamSpec] = &[
    id_param("seq", "The sequence."),
    ParamSpec {
        name: "key",
        kind: ParamKind::Text,
        required: true,
        help: "The slot's key, as the Key Slot sheet takes it (\"a\", \"3\", \"F5\"), or none to clear the slot. A key a command or the system holds is refused, as is another sequence's slot.",
    },
    ParamSpec {
        name: "modifiers",
        kind: ParamKind::Text,
        required: false,
        help: "Any of shift, ctrl, opt and cmd, '+'-separated, in any order (\"cmd+opt\"); none when not given. Not given with key none.",
    },
];

/// `sequence.make_reference` (gap slice Task 14, M11): named tracks and
/// a named range, all four together, or none for the selection.
const MAKE_REFERENCE_PARAMS: &[ParamSpec] = &[
    opt_id_param(
        "seq",
        "The sequence (give `seq`, `lanes`, `start` and `end` together, or none: the selection).",
    ),
    ParamSpec {
        name: "lanes",
        kind: ParamKind::Text,
        required: false,
        help: "Track IDs of `seq`, comma-separated: 1 to 64, each once (see state.get document).",
    },
    ParamSpec {
        name: "start",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: false,
        help: "The range's start tick (15360 per quarter note); the events from here move.",
    },
    ParamSpec {
        name: "end",
        kind: ParamKind::Int {
            min: 1,
            max: MAX_TICK,
        },
        required: false,
        help: "The range's end tick, after `start`; the new sequence is `end` - `start` long.",
    },
];

/// The longest loop count of a reference, as the model's.
const MAX_REFERENCE_LOOPS: i64 = 1 << 20;

/// `sequence.set_reference` (gap slice Task 14, M11): the reference
/// sheet's fields; one not given stays.
const SET_REFERENCE_PARAMS: &[ParamSpec] = &[
    id_param("event", "The reference (see state.get events)."),
    ParamSpec {
        name: "length",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_TICK,
        },
        required: false,
        help: "Per-use length in ticks (15360 per quarter note); 0 uses the referenced sequence's own length.",
    },
    ParamSpec {
        name: "loop_count",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_REFERENCE_LOOPS,
        },
        required: false,
        help: "How many times it plays; 0 repeats it until the per-use length is filled.",
    },
    ParamSpec {
        name: "transpose",
        kind: ParamKind::Int {
            min: -128,
            max: 127,
        },
        required: false,
        help: "Semitones (drum tracks' notes are never transposed).",
    },
];

/// A reference by its event (gap slice Task 14, M11).
const REFERENCE_PARAMS: &[ParamSpec] =
    &[id_param("event", "The reference (see state.get events).")];

/// `sequence.re_point` (gap slice Task 14, M11).
const RE_POINT_PARAMS: &[ParamSpec] = &[
    id_param("event", "The reference (see state.get events)."),
    id_param(
        "target",
        "The sequence it plays instead; never one that plays the reference's own sequence.",
    ),
];

/// `region.remove_fades` (gap slice Task 14, M11).
const REMOVE_FADES_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "events",
    kind: ParamKind::Text,
    required: false,
    help: "Audio region IDs, comma-separated: 1 to 64, each once (default: the selection).",
}];

/// `media.remove` (gap slice Task 15, M3): a media item by its ID. The
/// item and the regions that use it go; the audio file stays where it is
/// (the pool's retention rule trashes it only once no undo needs it).
const MEDIA_REMOVE_PARAMS: &[ParamSpec] = &[id_param(
    "media",
    "The media item to remove, with every region that uses it (see state.get media).",
)];

/// `file.set_song_info` (gap slice Task 15, M6): the Song Info sheet's
/// thirteen fields. A field not given stays; an empty text clears it.
const SONG_INFO_PARAMS: &[ParamSpec] = &[
    song_info_param("title", "The song's title."),
    song_info_param("artist", "The artist."),
    song_info_param("album", "The album."),
    song_info_param("original_artist", "The original artist."),
    song_info_param("composer", "The composer."),
    song_info_param("songwriter", "The songwriter."),
    song_info_param("producer", "The producer."),
    song_info_param("arranger", "The arranger."),
    song_info_param("year", "The year."),
    song_info_param("genre", "The genre."),
    song_info_param("copyright", "The copyright line."),
    song_info_param("website", "The website."),
    song_info_param("comment", "A free-form comment (may span lines)."),
];

/// The song info fields' names, in the Song Info sheet's order (the
/// model's `SongInfo::fields`).
pub const SONG_INFO_FIELDS: [&str; 13] = [
    "title",
    "artist",
    "album",
    "original_artist",
    "composer",
    "songwriter",
    "producer",
    "arranger",
    "year",
    "genre",
    "copyright",
    "website",
    "comment",
];

const fn song_info_param(name: &'static str, help: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        kind: ParamKind::Text,
        required: false,
        help,
    }
}

/// `file.set_song_info` with no field given.
pub const SONG_INFO_NEEDS: &str = "give at least one song info field (`title`, `artist`, `album`, `original_artist`, `composer`, `songwriter`, `producer`, `arranger`, `year`, `genre`, `copyright`, `website` or `comment`)";

/// `transport.set_click` (gap slice Task 15, L1): the metronome's three
/// settings in one step; one not given stays.
const SET_CLICK_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "on",
        kind: ParamKind::Flag,
        required: false,
        help: "Whether the click sounds.",
    },
    ParamSpec {
        name: "level_db",
        kind: ParamKind::Text,
        required: false,
        help: "The click level in dB as text, such as \"-12\" (-60 to 0).",
    },
    ParamSpec {
        name: "mode",
        kind: ParamKind::Choice(CLICK_MODES),
        required: false,
        help: "When it clicks: play_and_record (every beat while playing) or record_only (only while recording, pre-roll included).",
    },
];

/// `transport.set_click` with nothing to change.
pub const SET_CLICK_NEEDS: &str = "give at least one of `on`, `level_db` and `mode`";

const INJECT_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "port",
        kind: ParamKind::Text,
        required: true,
        help: "The MIDI source the bytes come from, as tracks name it.",
    },
    ParamSpec {
        name: "bytes",
        kind: ParamKind::Text,
        required: true,
        help: "Channel messages as hex bytes, e.g. \"90 3c 64 80 3c 00\".",
    },
];

/// What `automation.write` says about a `shape` it does not know.
pub const SHAPE_REFUSED: &str = "`shape` must be straight, hold, ease_in, ease_out or s_curve";

/// The names a `shape` argument of `automation.write` may take.
pub const SHAPE_NAMES: [&str; 5] = ["straight", "hold", "ease_in", "ease_out", "s_curve"];

/// A new song's first sequence is 0.
const AUTOMATION_SEQ: ParamSpec = ParamSpec {
    name: "seq",
    kind: ParamKind::Int {
        min: 0,
        max: MAX_EXACT_ID,
    },
    required: true,
    help: "The sequence (a top-level one).",
};

const AUTOMATION_TARGET: ParamSpec = ParamSpec {
    name: "target",
    kind: ParamKind::Text,
    required: true,
    help: "`fader:<strip>`, `pan:<strip>`, `mute:<strip>`, `solo:<strip>`, `send:<strip>:<n>` (n from 1), `param:<slot>:<param>` or `vca:<vca>` (a VCA's fader, which plays unless its mode is off: mixer.set_vca).",
};

const AUTOMATION_START: ParamSpec = ParamSpec {
    name: "start",
    kind: ParamKind::Int {
        min: 0,
        max: TICK_MAX,
    },
    required: true,
    help: "The range's first tick (15360 ticks per quarter note).",
};

const AUTOMATION_END: ParamSpec = ParamSpec {
    name: "end",
    kind: ParamKind::Int {
        min: 0,
        max: TICK_MAX,
    },
    required: true,
    help: "The range's last tick, after `start`.",
};

/// `automation.write` (plan 8e Ruling 1).
const AUTOMATION_WRITE_PARAMS: &[ParamSpec] = &[
    AUTOMATION_SEQ,
    AUTOMATION_TARGET,
    AUTOMATION_START,
    AUTOMATION_END,
    ParamSpec {
        name: "points",
        kind: ParamKind::Text,
        required: true,
        help: "Points as \"<tick>:<value> …\", separated by spaces, ticks rising within start to end, at most 1024 points in 32768 bytes; values in the target's units (dB for fader, send and vca, -144 to 12; percent for pan; 0 or 1 for mute and solo; the parameter's own range). Empty clears the range.",
    },
    ParamSpec {
        name: "shape",
        kind: ParamKind::Text,
        required: false,
        help: "Optional `shape`: straight (default), hold, ease_in, ease_out or s_curve, for every segment written.",
    },
];

/// `automation.set_shape`: the range and target of `automation.write`, and
/// the shape every segment of that target starting in `start..end` takes.
const AUTOMATION_SET_SHAPE_PARAMS: &[ParamSpec] = &[
    AUTOMATION_SEQ,
    AUTOMATION_TARGET,
    AUTOMATION_START,
    AUTOMATION_END,
    ParamSpec {
        name: "shape",
        kind: ParamKind::Text,
        required: true,
        help: "straight, hold, ease_in, ease_out or s_curve: the curve of each segment of the target that starts from `start` up to (not at) `end`.",
    },
];

/// What `automation.thin` says about an `amount` it does not know.
pub const AMOUNT_REFUSED: &str = "`amount` must be low, medium or high";

/// The names an `amount` argument of `automation.thin` may take.
pub const AMOUNT_NAMES: [&str; 3] = ["low", "medium", "high"];

/// `automation.thin`: the range and target of `automation.write`, and how
/// much may go.
const AUTOMATION_THIN_PARAMS: &[ParamSpec] = &[
    AUTOMATION_SEQ,
    AUTOMATION_TARGET,
    AUTOMATION_START,
    AUTOMATION_END,
    ParamSpec {
        name: "amount",
        kind: ParamKind::Text,
        required: false,
        help: "low, medium (default) or high: how far the line may move, 0.04, 0.1 or 0.2 dB for fader and send, 0.1, 0.25 or 0.5 % otherwise. Peaks and curved segments stay.",
    },
];

/// `ui.automation_lane`: which lane of which track the arrange view shows.
const UI_AUTOMATION_LANE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "track",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_EXACT_ID,
        },
        required: true,
        help: "The track, in the sequence the arrange view shows (see state.get document).",
    },
    ParamSpec {
        help: "`fader:<strip>`, `pan:<strip>`, `mute:<strip>`, `solo:<strip>`, `send:<strip>:<n>` (n from 1), `param:<slot>:<param>` or `vca:<vca>`. The master has no pan.",
        ..AUTOMATION_TARGET
    },
    ParamSpec {
        name: "on",
        kind: ParamKind::Flag,
        required: false,
        help: "Show (true) or hide (false) that target's automation display; absent toggles.",
    },
    ParamSpec {
        name: "height",
        kind: ParamKind::Int { min: 48, max: 400 },
        required: false,
        help: "How tall it is drawn, in points (48 is the usual height); it is shown when hidden. Not with `on` false.",
    },
];

/// `ui.tempo_lane`: shown or not, and how tall.
const UI_TEMPO_LANE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "on",
        kind: ParamKind::Flag,
        required: false,
        help: "Show it or not; absent toggles, or shows it when `height` is given.",
    },
    ParamSpec {
        name: "height",
        kind: ParamKind::Int { min: 48, max: 400 },
        required: false,
        help: "How tall it is drawn, in points (64 is the usual height); it is shown when hidden. Not with `on` false.",
    },
];

/// `ui.track_height`: a track's row in the arrange view.
const UI_TRACK_HEIGHT_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "track",
        kind: ParamKind::Int {
            min: 0,
            max: MAX_EXACT_ID,
        },
        required: true,
        help: "The track, in the sequence the arrange view shows (see state.get document).",
    },
    ParamSpec {
        name: "height",
        kind: ParamKind::Int { min: 48, max: 400 },
        required: true,
        help: "How tall its row is drawn, in points (48 is the usual height).",
    },
];

/// Every menu command, in menu order.
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        params: FORMAT_PARAMS,
        ..cmd("file.new", "File", "New", Some("⌘N"), false)
    },
    CommandSpec {
        params: OPEN_PARAMS,
        dialogs: OPEN_DIALOGS,
        ..cmd("file.open", "File", "Open…", Some("⌘O"), false)
    },
    cmd(
        "file.create_demo",
        "File",
        "Create Demo Project",
        None,
        false,
    ),
    cmd(
        "file.create_demo_audio",
        "File",
        "Create Demo Project with Audio",
        None,
        false,
    ),
    CommandSpec {
        class: Class::Add,
        params: IMPORT_PARAMS,
        dialogs: &[DialogSpec {
            name: "Open",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd("media.import", "File", "Import Audio…", Some("⇧⌘I"), true)
    },
    cmd("file.close", "File", "Close", Some("⌘W"), true),
    CommandSpec {
        class: Class::Change,
        params: SAVE_PATH,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "the document was never saved",
            always: false,
            answered_by: &["path"],
        }],
        ..cmd("file.save", "File", "Save", Some("⌘S"), true)
    },
    CommandSpec {
        params: SAVE_PATH,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd("file.save_as", "File", "Save As…", Some("⇧⌘S"), true)
    },
    CommandSpec {
        class: Class::Change,
        params: FORMAT_PARAMS,
        dialogs: &[DialogSpec {
            name: "Project Settings",
            when: "always",
            always: true,
            answered_by: &["rate", "depth"],
        }],
        ..cmd(
            "file.project_settings",
            "File",
            "Project Settings…",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Outward,
        params: BOUNCE_PARAMS,
        dialogs: &[DialogSpec {
            name: "Bounce",
            when: "always",
            always: true,
            answered_by: &["path", "add_to_project"],
        }],
        ..cmd("file.bounce", "File", "Bounce…", None, true)
    },
    CommandSpec {
        class: Class::Add,
        params: IMPORT_MIDI_PARAMS,
        dialogs: &[DialogSpec {
            name: "Open",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd("file.import_midi", "File", "Import MIDI File…", None, true)
    },
    CommandSpec {
        class: Class::Outward,
        params: EXPORT_MIDI_PARAMS,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "no path and no dry_run",
            always: false,
            answered_by: &["path"],
        }],
        ..cmd("file.export_midi", "File", "MIDI File…", None, true)
    },
    CommandSpec {
        class: Class::Outward,
        params: EXPORT_MIDI_CLIP_PARAMS,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "no path and no dry_run",
            always: false,
            answered_by: &["path"],
        }],
        ..cmd(
            "file.export_midi_clip",
            "File",
            "MIDI Clip File…",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Outward,
        params: FOR_DAW_PARAMS,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "no path and no dry_run",
            always: false,
            answered_by: &["path"],
        }],
        ..cmd(
            "file.export_for_daw",
            "File",
            "For Another DAW…",
            None,
            true,
        )
    },
    CommandSpec {
        params: IMPORT_DAWPROJECT_PARAMS,
        dialogs: &[
            DialogSpec {
                name: "Open",
                when: "always",
                always: true,
                answered_by: &["path"],
            },
            DialogSpec {
                name: "Return",
                when: "the file came from VizDAW and no mode",
                always: false,
                answered_by: &["mode"],
            },
            DialogSpec {
                name: "Open",
                when: "merge with no matching open project",
                always: false,
                answered_by: &["project"],
            },
        ],
        ..cmd("file.import_dawproject", "File", "DAWproject…", None, true)
    },
    CommandSpec {
        class: Class::Outward,
        params: EXPORT_DAWPROJECT_PARAMS,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "no path and no dry_run",
            always: false,
            answered_by: &["path"],
        }],
        ..cmd("file.export_dawproject", "File", "DAWproject…", None, true)
    },
    CommandSpec {
        params: IMPORT_AAF_PARAMS,
        dialogs: &[DialogSpec {
            name: "Open",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd("file.import_aaf", "File", "AAF…", None, true)
    },
    CommandSpec {
        params: IMPORT_STEMS_PARAMS,
        dialogs: &[DialogSpec {
            name: "Open",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd(
            "file.import_stems",
            "File",
            "Import Stems Folder…",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Outward,
        params: EXPORT_AAF_PARAMS,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "no path and no dry_run",
            always: false,
            answered_by: &["path"],
        }],
        ..cmd("file.export_aaf", "File", "AAF…", None, true)
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "file.interchange_report",
            "File",
            "Last Import or Export Report…",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        menu_item: false,
        params: CONVERT_PARAMS,
        ..cmd(
            "media.convert",
            "File",
            "Convert Media to Project Format",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        params: RELINK_PARAMS,
        dialogs: &[DialogSpec {
            name: "Relink",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd("media.relink", "File", "Relink Media…", None, true)
    },
    key_only(cmd("media.compact", "Media", "Compact Media", None, true)),
    CommandSpec {
        class: Class::Change,
        params: RENAME_PARAMS,
        dialogs: &[DialogSpec {
            name: "Rename Media",
            when: "always",
            always: true,
            answered_by: &["name"],
        }],
        ..key_only(cmd("media.rename", "Media", "Rename Media…", None, true))
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.undo", "Edit", "Undo", Some("⌘Z"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.redo", "Edit", "Redo", Some("⇧⌘Z"), true)
    },
    // Edit in panes (27.2.0): on the selected events, in the pane that
    // has the keys. A text field takes these keys first.
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.cut", "Edit", "Cut", Some("⌘X"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.copy", "Edit", "Copy", Some("⌘C"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.paste", "Edit", "Paste", Some("⌘V"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.duplicate", "Edit", "Duplicate", Some("⌘D"), true)
    },
    CommandSpec {
        class: Class::Change,
        yields: true,
        params: EDIT_REPEAT_PARAMS,
        dialogs: &[DialogSpec {
            name: "Repeat",
            when: "always",
            always: true,
            answered_by: &["count"],
        }],
        ..cmd("edit.repeat", "Edit", "Repeat", Some("⌘K"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.select_all", "Edit", "Select All", Some("⌘A"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "edit.split_at_playhead",
            "Edit",
            "Split at Playhead",
            None,
            true,
        )
    },
    // MIDI regions Task 19: the selected regions joined.
    CommandSpec {
        class: Class::Change,
        ..cmd("edit.join", "Edit", "Join", None, true)
    },
    // The region menu's Mute and Rename… on the selection, so keys can
    // be bound to them.
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "edit.mute_regions",
            "Edit",
            "Mute or Unmute Regions",
            None,
            true,
        )
    },
    // Loop ▸ as one switch (owner 2026-12-23).
    CommandSpec {
        class: Class::Change,
        yields: true,
        ..cmd(
            "edit.loop_regions",
            "Edit",
            "Loop or Unloop Regions",
            Some("⌘L"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        params: EDIT_RENAME_REGION_PARAMS,
        dialogs: &[DialogSpec {
            name: "Rename Region",
            when: "always",
            always: true,
            answered_by: &["name"],
        }],
        ..cmd("edit.rename_region", "Edit", "Rename Region", None, true)
    },
    cmd("window.mixer", "Window", "Mixer", Some("⌥⌘M"), true),
    cmd(
        "window.plugin_manager",
        "Window",
        "Plugin Manager",
        Some("⌥⌘P"),
        false,
    ),
    cmd("window.media_pool", "Window", "Media Pool", None, true),
    // Plan 8b Ruling 9: over a channel it only answers the notes' path.
    cmd("window.song_notes", "Window", "Song Notes", None, true),
    // Help slice: the Help menu's commands (spec ruling 5).
    CommandSpec {
        class: Class::Read,
        params: HELP_SEARCH_PARAMS,
        yields: true,
        help: "Opens the manual's search, with the words typed when given.",
        ..cmd("help.search", "Help", "Search…", Some("⇧⌘/"), false)
    },
    CommandSpec {
        class: Class::Read,
        params: HELP_MANUAL_PARAMS,
        help: "Opens the VizDAW Manual, at a page or section when given.",
        ..cmd("help.manual", "Help", "VizDAW Manual", None, false)
    },
    CommandSpec {
        class: Class::Read,
        help: "Opens Keyboard Shortcuts: every command and its key as you have set them.",
        ..cmd("help.shortcuts", "Help", "Keyboard Shortcuts", None, false)
    },
    CommandSpec {
        class: Class::Read,
        params: COMMAND_ID_PARAMS,
        help: "Points at a command in the app: opens its menu with it highlighted, or flashes its button.",
        ..key_only(cmd("help.show", "Help", "Show Command", None, false))
    },
    CommandSpec {
        help: "Opens the keyboard shortcuts as a page to print or save as PDF.",
        ..key_only(cmd(
            "help.print_shortcuts",
            "Help",
            "Print Keyboard Shortcuts…",
            None,
            false,
        ))
    },
    // Refused to Co-Producer: the log names other songs and folders.
    CommandSpec {
        params: SAVE_LOG_PARAMS,
        help: "Saves a copy of VizDAW's log of this run and the last three, to send with a bug report. Nothing is sent by itself.",
        dialogs: &[DialogSpec {
            name: "Save",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd("help.save_log", "Help", "Save Log File…", None, false)
    },
    cmd("ui.view_arrange", "View", "Arrange View", Some("⌃1"), true),
    cmd("ui.view_mix", "View", "Mix View", Some("⌃2"), true),
    CommandSpec {
        params: ON,
        ..cmd("ui.toggle_left", "View", "Left Pane", Some("⌃⌘←"), true)
    },
    CommandSpec {
        params: ON,
        ..cmd("ui.toggle_bottom", "View", "Bottom Pane", Some("⌃⌘↓"), true)
    },
    CommandSpec {
        params: ON,
        ..cmd("ui.toggle_right", "View", "Right Pane", Some("⌃⌘→"), true)
    },
    CommandSpec {
        params: UI_PANE_PARAMS,
        ..key_only(cmd("ui.pane", "View", "Set Pane", None, true))
    },
    // The arrange view's tempo lane and automation lanes. They only change
    // what the window shows, so Co-Producer runs them without a preview
    // (class read, for these commands alone).
    CommandSpec {
        class: Class::Read,
        params: UI_TEMPO_LANE_PARAMS,
        ..key_only(cmd(
            "ui.tempo_lane",
            "View",
            "Show or Hide Tempo Curve",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Read,
        params: UI_AUTOMATION_LANE_PARAMS,
        ..key_only(cmd(
            "ui.automation_lane",
            "View",
            "Show or Hide Automation Curve",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Read,
        params: UI_TRACK_HEIGHT_PARAMS,
        ..key_only(cmd(
            "ui.track_height",
            "View",
            "Set Track Height",
            None,
            true,
        ))
    },
    CommandSpec {
        params: UI_THEME_PARAMS,
        ..key_only(cmd("ui.theme", "View", "Theme", None, false))
    },
    // Groups-vcas-transport Ruling 18: the bar's items, app-wide; the app
    // checks the grammar (exactly one cluster, at most 64 items).
    CommandSpec {
        params: UI_TRANSPORT_BAR_PARAMS,
        ..key_only(cmd(
            "ui.set_transport_bar",
            "View",
            "Set Transport Bar",
            None,
            false,
        ))
    },
    key_only(cmd(
        "ui.reset_transport_bar",
        "View",
        "Reset Transport Bar",
        None,
        false,
    )),
    // Groups-vcas-transport Task 12: the View menu's sheet; over the
    // channel it is only ever `dialog_required` (no sheet opens).
    CommandSpec {
        dialogs: &[DialogSpec {
            name: "Customize Transport Bar",
            when: "always",
            always: true,
            answered_by: &[],
        }],
        ..cmd(
            "ui.customize_transport",
            "View",
            "Customize Transport Bar…",
            None,
            false,
        )
    },
    cmd(
        "editors.piano_roll",
        "Editors",
        "Piano Roll",
        Some("⌘1"),
        true,
    ),
    cmd("editors.list", "Editors", "List", Some("⌘2"), true),
    cmd(
        "editors.strip_chart",
        "Editors",
        "Strip Chart",
        Some("⌘3"),
        true,
    ),
    cmd(
        "editors.drum_grid",
        "Editors",
        "Drum Grid",
        Some("⌘4"),
        true,
    ),
    cmd(
        "editors.audio_editor",
        "Editors",
        "Audio Editor",
        Some("⌘5"),
        true,
    ),
    CommandSpec {
        yields: true,
        ..key_only(cmd(
            "editors.step_editor",
            "Editors",
            "Step Editor",
            Some("⌘6"),
            true,
        ))
    },
    cmd(
        "editors.piano_roll_window",
        "Editors",
        "Open Piano Roll in Window",
        Some("⌥⌘1"),
        true,
    ),
    cmd(
        "editors.list_window",
        "Editors",
        "Open List in Window",
        Some("⌥⌘2"),
        true,
    ),
    cmd(
        "editors.strip_chart_window",
        "Editors",
        "Open Strip Chart in Window",
        Some("⌥⌘3"),
        true,
    ),
    cmd(
        "editors.drum_grid_window",
        "Editors",
        "Open Drum Grid in Window",
        Some("⌥⌘4"),
        true,
    ),
    CommandSpec {
        yields: true,
        ..key_only(cmd(
            "editors.step_editor_window",
            "Editors",
            "Open Step Editor in Window",
            Some("⌥⌘6"),
            true,
        ))
    },
    cmd(
        "editors.close_detail",
        "Editors",
        "Close Detail Editor",
        None,
        true,
    ),
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "editors.insert_event",
            "Editors",
            "Insert Event",
            Some("⌘I"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "editors.nudge_earlier",
            "Editors",
            "Nudge Earlier",
            Some("⌥←"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "editors.nudge_later",
            "Editors",
            "Nudge Later",
            Some("⌥→"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("editors.nudge_up", "Editors", "Nudge Up", Some("⌥↑"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "editors.nudge_down",
            "Editors",
            "Nudge Down",
            Some("⌥↓"),
            true,
        )
    },
    CommandSpec {
        params: ON,
        ..cmd("editors.snap", "Editors", "Snap to Grid", Some("G"), true)
    },
    cmd("editors.tool_arrow", "Editors", "Arrow Tool", None, true),
    cmd("editors.tool_pencil", "Editors", "Pencil Tool", None, true),
    cmd("editors.tool_eraser", "Editors", "Eraser Tool", None, true),
    // Owner 2026-12-25: C, for cut.
    cmd(
        "editors.tool_split",
        "Editors",
        "Split Tool",
        Some("C"),
        true,
    ),
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "modify.select_by_rule",
            "Modify",
            "Select by Rule…",
            Some("⌃⌘S"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "modify.transpose",
            "Modify",
            "Transpose…",
            Some("⌃⌘T"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("modify.quantize", "Modify", "Quantize…", Some("⌃⌘U"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "modify.change",
            "Modify",
            "Change Values…",
            Some("⌃⌘M"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("modify.move", "Modify", "Move…", Some("⌃⌘V"), true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("modify.again", "Modify", "Modify Again", Some("⌃⌘R"), true)
    },
    CommandSpec {
        class: Class::Change,
        params: &[ParamSpec {
            name: "name",
            kind: ParamKind::Text,
            required: true,
            help: "The template to run (Modify > Templates).",
        }],
        ..cmd("modify.template", "Modify", "Templates", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: ON,
        ..cmd(
            "modify.exact_mode",
            "Modify",
            "Exact Mode",
            Some("⌃⌘E"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        params: MAKE_REFERENCE_PARAMS,
        ..cmd(
            "sequence.make_reference",
            "Sequence",
            "Make Reference from Selection",
            Some("⌥⌘R"),
            true,
        )
    },
    cmd(
        "sequence.back",
        "Sequence",
        "Back to Parent Sequence",
        Some("⌘["),
        true,
    ),
    CommandSpec {
        class: Class::Change,
        params: DRUM_ADD_ROW_PARAMS,
        ..cmd("drum.add_row", "Drum", "Add Drum Row", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: DRUM_RENAME_ROW_PARAMS,
        ..key_only(cmd(
            "drum.rename_row",
            "Drum",
            "Rename Drum Row",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: DRUM_ROW_NOTE_PARAMS,
        ..key_only(cmd(
            "drum.set_row_note",
            "Drum",
            "Set Drum Row Note",
            None,
            true,
        ))
    },
    CommandSpec {
        params: ON,
        ..cmd("drum.show_velocity", "Drum", "Show Velocity", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: DRUM_ROW_PARAMS,
        ..cmd(
            "drum.split_row",
            "Drum",
            "Split Row to Own Track",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Remove,
        params: DRUM_ROW_PARAMS,
        ..cmd("drum.remove_row", "Drum", "Remove Drum Row", None, true)
    },
    CommandSpec {
        params: ON,
        ..cmd("drum.timeline", "Drum", "Timeline View", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: NORMALIZE_PARAMS,
        dialogs: &[DialogSpec {
            name: "Normalize",
            when: "always",
            always: true,
            answered_by: &["peak_db"],
        }],
        ..cmd("region.normalize", "Region", "Normalize…", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "region.fade_in_to_cursor",
            "Region",
            "Fade In to Cursor",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "region.fade_out_from_cursor",
            "Region",
            "Fade Out from Cursor",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Remove,
        params: REMOVE_FADES_PARAMS,
        ..cmd("region.remove_fades", "Region", "Remove Fades", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: CROSSFADE_PARAMS,
        ..cmd("region.crossfade", "Region", "Crossfade", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: SET_FADE_SHAPE_PARAMS,
        ..key_only(cmd(
            "region.set_fade_shape",
            "Region",
            "Set Fade Shape",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: REMOVE_CROSSFADE_PARAMS,
        ..cmd(
            "region.remove_crossfade",
            "Region",
            "Remove Crossfade",
            None,
            true,
        )
    },
    CommandSpec {
        params: EXTERNAL_PARAMS,
        dialogs: &[DialogSpec {
            name: "Choose External Editor",
            when: "no editor is set in Settings > Editing",
            always: false,
            answered_by: &["app"],
        }],
        ..cmd(
            "region.open_external",
            "Region",
            "Open in External Editor",
            None,
            true,
        )
    },
    cmd(
        "region.reload_external",
        "Region",
        "Reload External Edit",
        None,
        true,
    ),
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.play_stop",
            "Transport",
            "Play / Stop",
            Some("Space"),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        ..cmd("transport.stop", "Transport", "Stop", Some("S"), true)
    },
    // A surface's Play: only starts (plan 5f-1 Ruling 5).
    CommandSpec {
        class: Class::Read,
        ..key_only(cmd("transport.play", "Transport", "Play", None, true))
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.play_selection",
            "Transport",
            "Play Selection",
            Some("⌥Space"),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.play_from_selection",
            "Transport",
            "Play from Selection",
            Some("⇧Space"),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.play_from_edit_in",
            "Transport",
            "Play from Edit-In",
            Some("Y"),
            true,
        )
    },
    cmd("transport.record", "Transport", "Record", Some("R"), true),
    CommandSpec {
        class: Class::Read,
        ..cmd("transport.scrub", "Transport", "Scrub", Some("K"), true)
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.return_to_start",
            "Transport",
            "Return to Start",
            Some("Return"),
            true,
        )
    },
    // Plan 7d Ruling 4: a click (or the menu, or the channel) steps one
    // bar; the keys are new defaults, so they give way (ruling I3).
    CommandSpec {
        class: Class::Read,
        extra_keys: &["Keypad-"],
        yields: true,
        ..cmd("transport.rewind", "Transport", "Rewind", Some("⇧,"), true)
    },
    CommandSpec {
        class: Class::Read,
        extra_keys: &["Keypad+"],
        yields: true,
        ..cmd(
            "transport.fast_forward",
            "Transport",
            "Fast Forward",
            Some("⇧."),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.previous_marker",
            "Transport",
            "Previous Marker",
            Some(","),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.next_marker",
            "Transport",
            "Next Marker",
            Some("."),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        params: ON,
        ..cmd("transport.loop", "Transport", "Loop", Some("L"), true)
    },
    // Slice s88 Task 10: the shown (or named) sequence's loop range. Set
    // and Clear leave Loop's switch alone; Set Loop to Selection turns it
    // on, so it is the composer's alone.
    CommandSpec {
        class: Class::Change,
        params: SET_LOOP_RANGE_PARAMS,
        ..key_only(cmd(
            "transport.set_loop_range",
            "Transport",
            "Set Loop Range",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: LOOP_SEQ_PARAMS,
        ..cmd(
            "transport.clear_loop_range",
            "Transport",
            "Clear Loop Range",
            None,
            true,
        )
    },
    cmd(
        "transport.loop_to_selection",
        "Transport",
        "Set Loop to Selection",
        None,
        true,
    ),
    // Slice s88 Task 10b: a tempo or meter change in the shown (or named)
    // sequence at the playhead (or `tick`). The menu leaves the value to
    // type in the List; the channel and Co-Producer give it.
    CommandSpec {
        class: Class::Change,
        params: INSERT_TEMPO_PARAMS,
        ..cmd(
            "transport.insert_tempo",
            "Transport",
            "Insert Tempo Change",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        params: INSERT_METER_PARAMS,
        ..cmd(
            "transport.insert_meter",
            "Transport",
            "Insert Meter Change",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("transport.tap_tempo", "Transport", "Tap Tempo", None, true)
    },
    CommandSpec {
        params: ON,
        ..cmd("transport.overdub", "Transport", "Overdub", Some("O"), true)
    },
    CommandSpec {
        params: ON,
        ..cmd("transport.punch", "Transport", "Punch", Some("I"), true)
    },
    CommandSpec {
        params: ON,
        ..cmd("transport.click", "Transport", "Click", None, true)
    },
    CommandSpec {
        params: CLICK_LEVEL_PARAMS,
        ..key_only(cmd(
            "transport.set_click_level",
            "Transport",
            "Click Level",
            None,
            true,
        ))
    },
    CommandSpec {
        params: CLICK_MODE_PARAMS,
        ..key_only(cmd(
            "transport.set_click_mode",
            "Transport",
            "Click Mode",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.go_position",
            "Transport",
            "Go to Position Field",
            Some("P"),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.go_edit_in",
            "Transport",
            "Go to Edit-In Field",
            Some("E"),
            true,
        )
    },
    CommandSpec {
        class: Class::Read,
        ..cmd(
            "transport.go_punch",
            "Transport",
            "Go to Punch Fields",
            Some("U"),
            true,
        )
    },
    cmd(
        "transport.arm_previous",
        "Transport",
        "Arm Previous Track",
        Some("⌥⇧↑"),
        true,
    ),
    cmd(
        "transport.arm_next",
        "Transport",
        "Arm Next Track",
        Some("⌥⇧↓"),
        true,
    ),
    CommandSpec {
        params: ON,
        ..cmd("step.entry", "Step", "Step Entry", Some("T"), true)
    },
    step("step.whole", "Whole Note", "1", &["Keypad1"]),
    step("step.half", "Half Note", "2", &["Keypad2"]),
    step("step.quarter", "Quarter Note", "3", &["Keypad3"]),
    step("step.eighth", "Eighth Note", "4", &["Keypad4"]),
    step("step.sixteenth", "Sixteenth Note", "5", &["Keypad5"]),
    step(
        "step.thirty_second",
        "Thirty-Second Note",
        "6",
        &["Keypad6"],
    ),
    step("step.dot", "Dotted", ".", &["Keypad."]),
    step("step.triplet", "Triplet", "/", &["Keypad/"]),
    step("step.tie", "Tie", "=", &["Keypad+"]),
    step("step.rest", "Rest", "0", &["Keypad0"]),
    step("step.delete_last", "Delete Last Step", "Delete", &[]),
    CommandSpec {
        params: &[ParamSpec {
            name: "pitches",
            kind: ParamKind::Text,
            required: true,
            help: "The chord to enter: note numbers or names (`60 64 67`, `C4 E4 G4`).",
        }],
        ..key_only(cmd("step.notes", "Step", "Enter Notes", None, true))
    },
    key_only(cmd(
        "record.keep_pass",
        "Record",
        "Keep Loop Pass",
        None,
        true,
    )),
    key_only(cmd(
        "record.discard_pass",
        "Record",
        "Discard Since Last Keep",
        None,
        true,
    )),
    CommandSpec {
        params: RECORD_SET_PARAMS,
        ..key_only(cmd("record.set", "Record", "Record Options", None, true))
    },
    CommandSpec {
        params: RECOVER_PARAMS,
        ..key_only(cmd(
            "record.recover",
            "Record",
            "Recover Recordings",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_INPUT_PARAMS,
        ..key_only(cmd(
            "lane.set_input",
            "Track",
            "Set Track Input",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_MONITOR_PARAMS,
        ..key_only(cmd(
            "lane.set_monitor",
            "Track",
            "Set Track Monitor",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_OUTPUT_PARAMS,
        ..key_only(cmd(
            "lane.set_output",
            "Track",
            "Set Track Output",
            None,
            true,
        ))
    },
    // Gap slice Task 6: the track and strip edits.
    CommandSpec {
        class: Class::Change,
        params: TRACK_FLAGS_PARAMS,
        ..key_only(cmd(
            "track.set_flags",
            "Track",
            "Set Track Mute and Solo",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: RENAME_STRIP_PARAMS,
        ..key_only(cmd(
            "mixer.rename_strip",
            "Mixer",
            "Rename Strip",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_DESTINATION_PARAMS,
        ..key_only(cmd(
            "lane.set_destination",
            "Track",
            "Set Track MIDI Destination",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_PLAY_QUANTIZE_PARAMS,
        ..key_only(cmd(
            "lane.set_play_quantize",
            "Track",
            "Set Play Quantize",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_PLAY_SHIFT_PARAMS,
        ..key_only(cmd(
            "lane.set_play_shift",
            "Track",
            "Set Play Shift",
            None,
            true,
        ))
    },
    // Gap slice Task 7: the region edits (H2).
    CommandSpec {
        class: Class::Change,
        params: REGION_GAIN_PARAMS,
        ..key_only(cmd(
            "region.set_gain",
            "Region",
            "Set Region Gain",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_RENAME_PARAMS,
        ..key_only(cmd("region.rename", "Region", "Rename Region", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_MOVE_PARAMS,
        ..key_only(cmd("region.move", "Region", "Move Region", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_COPY_PARAMS,
        ..key_only(cmd("region.copy", "Region", "Copy Region", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_TRIM_PARAMS,
        ..key_only(cmd("region.trim", "Region", "Trim Region", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_SPLIT_PARAMS,
        ..key_only(cmd("region.split", "Region", "Split Region", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: REGION_DELETE_PARAMS,
        ..key_only(cmd("region.delete", "Region", "Delete Region", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_FADES_PARAMS,
        ..key_only(cmd(
            "region.set_fades",
            "Region",
            "Set Region Fades",
            None,
            true,
        ))
    },
    // MIDI regions Task 17: a region's mute and an empty MIDI region.
    CommandSpec {
        class: Class::Change,
        params: REGION_MUTE_PARAMS,
        ..key_only(cmd("region.mute", "Region", "Mute Region", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_BOUNCE_PARAMS,
        dialogs: BOUNCE_IN_PLACE_DIALOGS,
        help: "Puts what the regions sound like on a new track, as audio, and mutes them. Co-Producer puts it last in a plan: the new track comes later, so it deletes or changes the old one in a new request. Normalize, Import MIDI File, Loop to Track and what converts or relinks media go in a request before it.",
        ..key_only(cmd(
            "region.bounce_in_place",
            "Region",
            "Bounce in Place",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: REGION_CREATE_PARAMS,
        ..key_only(cmd("region.create", "Region", "Create Region", None, true))
    },
    // MIDI regions Task 18: a MIDI region's loop.
    CommandSpec {
        class: Class::Change,
        params: REGION_LOOP_PARAMS,
        ..key_only(cmd("region.loop", "Region", "Loop Region", None, true))
    },
    // MIDI regions Task 19: MIDI regions joined into one.
    CommandSpec {
        class: Class::Change,
        params: REGION_JOIN_PARAMS,
        ..key_only(cmd("region.join", "Region", "Join Regions", None, true))
    },
    // Gap slice Task 8: the MIDI writes (H3).
    CommandSpec {
        class: Class::Change,
        params: WRITE_NOTES_PARAMS,
        ..key_only(cmd("midi.write_notes", "MIDI", "Write Notes", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: DELETE_NOTES_PARAMS,
        ..key_only(cmd("midi.delete_notes", "MIDI", "Delete Notes", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MOVE_NOTES_PARAMS,
        ..key_only(cmd("midi.move_notes", "MIDI", "Move Notes", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_NOTES_PARAMS,
        ..key_only(cmd("midi.set_notes", "MIDI", "Set Notes", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: WRITE_CONTROLLER_PARAMS,
        ..key_only(cmd(
            "midi.write_controller",
            "MIDI",
            "Write Controller",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_INPUT_FX_PARAMS,
        ..key_only(cmd(
            "lane.set_input_fx",
            "Track",
            "Set Input Effects",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_FX_ACTS_ON_PARAMS,
        ..key_only(cmd(
            "lane.set_fx_acts_on",
            "Track",
            "Set MIDI Effects Mode",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_MPE_PARAMS,
        ..key_only(cmd("lane.set_mpe", "Track", "Set Track MPE", None, true))
    },
    CommandSpec {
        params: INJECT_PARAMS,
        ..key_only(cmd("midi.inject", "MIDI", "Inject MIDI", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: TRACK_SYNTH_PARAMS,
        ..key_only(cmd("lane.track_synth", "Track", "Track Synth", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: RETURN_LATENCY_PARAMS,
        ..key_only(cmd(
            "destination.set_return_latency",
            "Destination",
            "Set Return Latency",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_SOUND_PARAMS,
        ..key_only(cmd(
            "destination.set_sound",
            "Destination",
            "Set Built-in Synth Sound",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MIDI_MIX_PARAMS,
        ..key_only(cmd(
            "destination.set_midi_mix",
            "Destination",
            "Set MIDI Mix",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: DEST_MPE_PARAMS,
        ..key_only(cmd(
            "destination.set_mpe",
            "Destination",
            "Set Destination MPE",
            None,
            true,
        ))
    },
    CommandSpec {
        params: MEASURE_RETURN_PARAMS,
        ..key_only(cmd(
            "destination.measure_return",
            "Destination",
            "Measure Return Latency",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: ADD_MIDI_PARAMS,
        ..key_only(cmd(
            "destination.add_midi",
            "Destination",
            "New MIDI Destination",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: EDIT_MIDI_PARAMS,
        ..key_only(cmd(
            "destination.edit_midi",
            "Destination",
            "Edit Destination",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: AUTOMATION_MODE_PARAMS,
        ..key_only(cmd(
            "automation.set_mode",
            "Mixer",
            "Set Automation Mode",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: AUTOMATION_GESTURE_PARAMS,
        ..key_only(cmd(
            "automation.gesture",
            "Mixer",
            "Automation Gesture",
            None,
            true,
        ))
    },
    // Release every touch the control channel holds, e.g. after a script
    // stopped mid-gesture (release-fixes Task 4, Decision 2). App-wide,
    // so refused to Co-Producer (plan 8e Task 6b; 8a Ruling 5).
    CommandSpec {
        ..key_only(cmd(
            "automation.release_all",
            "Mixer",
            "Release Channel Touches",
            None,
            true,
        ))
    },
    // Plan 8e Ruling 1: automation as real points, through a preview.
    CommandSpec {
        class: Class::Change,
        params: AUTOMATION_WRITE_PARAMS,
        ..key_only(cmd(
            "automation.write",
            "Mixer",
            "Write Automation",
            None,
            true,
        ))
    },
    // Curve shapes of written automation, through a preview like the write.
    CommandSpec {
        class: Class::Change,
        params: AUTOMATION_SET_SHAPE_PARAMS,
        ..key_only(cmd(
            "automation.set_shape",
            "Mixer",
            "Set Curve Shape",
            None,
            true,
        ))
    },
    // Thinning written automation, through a preview too. The menu's three
    // act on the selection.
    CommandSpec {
        class: Class::Change,
        params: AUTOMATION_THIN_PARAMS,
        ..key_only(cmd(
            "automation.thin",
            "Mixer",
            "Thin Automation",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("automation.mode.off", "Automation", "Off", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("automation.mode.read", "Automation", "Read", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("automation.mode.touch", "Automation", "Touch", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("automation.mode.latch", "Automation", "Latch", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("automation.mode.write", "Automation", "Write", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("automation.mode.trim", "Automation", "Trim", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "automation.thin_low",
            "Automation",
            "Thin Automation (Low)",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "automation.thin_medium",
            "Automation",
            "Thin Automation (Medium)",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "automation.thin_high",
            "Automation",
            "Thin Automation (High)",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        params: ON,
        ..cmd(
            "automation.suspend",
            "Automation",
            "Suspend Automation",
            None,
            false,
        )
    },
    CommandSpec {
        params: SURFACE_ADD_PARAMS,
        ..key_only(cmd("surface.add", "Surfaces", "Add Surface", None, false))
    },
    CommandSpec {
        params: SURFACE_ID_PARAMS,
        ..key_only(cmd(
            "surface.remove",
            "Surfaces",
            "Remove Surface",
            None,
            false,
        ))
    },
    CommandSpec {
        params: SURFACE_INJECT_PARAMS,
        ..key_only(cmd(
            "surface.inject",
            "Surfaces",
            "Inject Surface Bytes",
            None,
            true,
        ))
    },
    CommandSpec {
        params: SURFACE_LEARN_PARAMS,
        ..key_only(cmd("surface.learn", "Surfaces", "MIDI Learn", None, true))
    },
    CommandSpec {
        params: SURFACE_LEARN_PARAMS,
        ..key_only(cmd(
            "surface.unlearn",
            "Surfaces",
            "Remove MIDI Learn",
            None,
            true,
        ))
    },
    CommandSpec {
        params: AUDIO_SET_PARAMS,
        ..key_only(cmd("audio.set", "Audio", "Audio Settings", None, false))
    },
    locator(Class::Read, "locator.go_0", "Go to Locator 0", "0"),
    locator(Class::Read, "locator.go_1", "Go to Locator 1", "1"),
    locator(Class::Read, "locator.go_2", "Go to Locator 2", "2"),
    locator(Class::Read, "locator.go_3", "Go to Locator 3", "3"),
    locator(Class::Read, "locator.go_4", "Go to Locator 4", "4"),
    locator(Class::Read, "locator.go_5", "Go to Locator 5", "5"),
    locator(Class::Read, "locator.go_6", "Go to Locator 6", "6"),
    locator(Class::Read, "locator.go_7", "Go to Locator 7", "7"),
    locator(Class::Read, "locator.go_8", "Go to Locator 8", "8"),
    locator(Class::Read, "locator.go_9", "Go to Locator 9", "9"),
    locator(Class::Change, "locator.set_0", "Set Locator 0", "⌥0"),
    locator(Class::Change, "locator.set_1", "Set Locator 1", "⌥1"),
    locator(Class::Change, "locator.set_2", "Set Locator 2", "⌥2"),
    locator(Class::Change, "locator.set_3", "Set Locator 3", "⌥3"),
    locator(Class::Change, "locator.set_4", "Set Locator 4", "⌥4"),
    locator(Class::Change, "locator.set_5", "Set Locator 5", "⌥5"),
    locator(Class::Change, "locator.set_6", "Set Locator 6", "⌥6"),
    locator(Class::Change, "locator.set_7", "Set Locator 7", "⌥7"),
    locator(Class::Change, "locator.set_8", "Set Locator 8", "⌥8"),
    locator(Class::Change, "locator.set_9", "Set Locator 9", "⌥9"),
    locator(Class::Change, "locator.clear_0", "Clear Locator 0", "⌥⇧0"),
    locator(Class::Change, "locator.clear_1", "Clear Locator 1", "⌥⇧1"),
    locator(Class::Change, "locator.clear_2", "Clear Locator 2", "⌥⇧2"),
    locator(Class::Change, "locator.clear_3", "Clear Locator 3", "⌥⇧3"),
    locator(Class::Change, "locator.clear_4", "Clear Locator 4", "⌥⇧4"),
    locator(Class::Change, "locator.clear_5", "Clear Locator 5", "⌥⇧5"),
    locator(Class::Change, "locator.clear_6", "Clear Locator 6", "⌥⇧6"),
    locator(Class::Change, "locator.clear_7", "Clear Locator 7", "⌥⇧7"),
    locator(Class::Change, "locator.clear_8", "Clear Locator 8", "⌥⇧8"),
    locator(Class::Change, "locator.clear_9", "Clear Locator 9", "⌥⇧9"),
    // Gap slice Task 17: the layout's marks and record modes, named.
    CommandSpec {
        class: Class::Change,
        params: SET_OVERDUB_PARAMS,
        ..key_only(cmd(
            "transport.set_overdub",
            "Transport",
            "Set Overdub",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_PUNCH_PARAMS,
        ..key_only(cmd(
            "transport.set_punch",
            "Transport",
            "Set Punch Range",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: LOCATOR_SET_PARAMS,
        ..key_only(cmd("locator.set", "Transport", "Set Locator", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: LOCATOR_CLEAR_PARAMS,
        ..key_only(cmd(
            "locator.clear",
            "Transport",
            "Clear Locator",
            None,
            true,
        ))
    },
    CommandSpec {
        params: KEYS_PATH,
        dialogs: &[DialogSpec {
            name: "Save",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..key_only(cmd(
            "keys.save",
            "Key Bindings",
            "Save Key Bindings…",
            None,
            false,
        ))
    },
    CommandSpec {
        params: KEYS_PATH,
        dialogs: &[DialogSpec {
            name: "Open",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..key_only(cmd(
            "keys.load",
            "Key Bindings",
            "Load Key Bindings…",
            None,
            false,
        ))
    },
    key_only(cmd(
        "keys.reset",
        "Key Bindings",
        "Reset Key Bindings",
        None,
        false,
    )),
    CommandSpec {
        params: COMMAND_ID_PARAMS,
        help: "Opens Settings › Keys with this command selected.",
        ..key_only(cmd(
            "keys.edit",
            "Key Bindings",
            "Edit Key in Settings…",
            None,
            false,
        ))
    },
    CommandSpec {
        class: Class::Add,
        params: NEW_TRACK_PARAMS,
        yields: true,
        ..cmd(
            "track.new_audio",
            "Track",
            "New Audio Track",
            Some("⌥⌘A"),
            true,
        )
    },
    CommandSpec {
        class: Class::Add,
        params: NEW_TRACK_PARAMS,
        yields: true,
        ..cmd(
            "track.new_instrument",
            "Track",
            "New Instrument Track",
            Some("⌥⌘S"),
            true,
        )
    },
    CommandSpec {
        class: Class::Add,
        params: NEW_TRACK_PARAMS,
        yields: true,
        ..cmd(
            "track.new_midi",
            "Track",
            "New MIDI Track",
            Some("⌥⌘X"),
            true,
        )
    },
    CommandSpec {
        class: Class::Add,
        params: TRACK_PARAMS,
        ..cmd("track.duplicate", "Track", "Duplicate Track", None, true)
    },
    CommandSpec {
        class: Class::Remove,
        params: TRACK_PARAMS,
        ..cmd("track.delete", "Track", "Delete Track", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: TRACK_RENAME_PARAMS,
        dialogs: &[DialogSpec {
            name: "Rename Track",
            when: "always",
            always: true,
            answered_by: &["name"],
        }],
        ..cmd("track.rename", "Track", "Rename Track", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: TRACK_BOUNCE_PARAMS,
        dialogs: BOUNCE_IN_PLACE_DIALOGS,
        help: "Puts what the track sounds like on a new track, as audio, and mutes the old one. Co-Producer puts it last in a plan: the new track comes later, so it deletes or changes the old one in a new request. Normalize, Import MIDI File, Loop to Track and what converts or relinks media go in a request before it.",
        ..cmd(
            "track.bounce_in_place",
            "Track",
            "Bounce in Place",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "track.select_previous",
            "Track",
            "Select Previous Track",
            Some("↑"),
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "track.select_next",
            "Track",
            "Select Next Track",
            Some("↓"),
            true,
        )
    },
    // Hiding and locking tracks: offered with `track_flags::OFFERED`.
    CommandSpec {
        class: Class::Change,
        ..cmd("track.hide", "Track", "Hide Track", None, true)
    },
    CommandSpec {
        class: Class::Change,
        ..cmd(
            "track.show_all_hidden",
            "Track",
            "Show All Hidden Tracks",
            None,
            true,
        )
    },
    CommandSpec {
        class: Class::Change,
        ..cmd("track.lock", "Track", "Lock Track", None, true)
    },
    // Plan 8b Ruling 1: the composer's act alone, so refused to Co-Producer.
    CommandSpec {
        params: TRACK_PARAMS,
        ..cmd("track.make_mine", "Track", "Make Mine", None, true)
    },
    // Plan 5c-2 takes Ruling 6: the Takes menu's three, without dialogs.
    CommandSpec {
        class: Class::Change,
        params: TAKE_PARAMS,
        ..cmd("track.choose_take", "Track", "Choose Take", None, true)
    },
    CommandSpec {
        class: Class::Change,
        params: TAKE_RENAME_PARAMS,
        ..cmd("track.rename_take", "Track", "Rename Take", None, true)
    },
    CommandSpec {
        class: Class::Remove,
        params: TAKE_PARAMS,
        ..cmd("track.delete_take", "Track", "Delete Take", None, true)
    },
    CommandSpec {
        params: NEW_CHANNEL_EQ_PARAMS,
        ..key_only(cmd(
            "plugins.new_channel_eq",
            "Settings",
            "Put an EQ on New Channels",
            None,
            false,
        ))
    },
    CommandSpec {
        params: SHOW_PANELS_PARAMS,
        ..key_only(cmd(
            "plugins.show_panels",
            "Settings",
            "Show Plug-in Panels",
            None,
            false,
        ))
    },
    CommandSpec {
        class: Class::Read,
        params: SHOW_PRESETS_FOLDER_PARAMS,
        help: "Shows the folder with your own plug-in presets in the file manager.",
        ..key_only(cmd(
            "plugins.show_presets_folder",
            "Settings",
            "Show Presets Folder",
            None,
            false,
        ))
    },
    #[cfg(feature = "multiq-install")]
    CommandSpec {
        params: INSTALL_MULTIQ_PARAMS,
        dialogs: &[DialogSpec {
            name: "Replace",
            when: "a Multi-Q.component is already in the Components folder",
            always: false,
            answered_by: &["replace"],
        }],
        ..key_only(cmd(
            "plugins.install_multiq",
            "Settings",
            "Install Multi-Q for Other Apps",
            None,
            false,
        ))
    },
    CommandSpec {
        params: PLUGINS_DEFAULT_EQ_PARAMS,
        ..key_only(cmd(
            "plugins.default_eq",
            "Settings",
            "EQ for New Channels",
            None,
            false,
        ))
    },
    // Gap slice Task 19 (M1, M2, M5, M6): reads that show the composer
    // what Co-Producer means, and the plug-in scan.
    CommandSpec {
        class: Class::Read,
        params: SELECTION_SET_PARAMS,
        ..key_only(cmd("selection.set", "Edit", "Set Selection", None, true))
    },
    CommandSpec {
        class: Class::Read,
        params: SEQUENCE_SHOW_PARAMS,
        ..key_only(cmd(
            "sequence.show",
            "Sequence",
            "Show Sequence",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Read,
        params: MEDIA_USERS_PARAMS,
        ..key_only(cmd("media.users", "Media", "Media Users", None, true))
    },
    // Refused here; a read for Co-Producer only (spec §12 C5).
    CommandSpec {
        params: PLUGINS_RESCAN_PARAMS,
        ..key_only(cmd(
            "plugins.rescan",
            "Settings",
            "Rescan Plug-ins",
            None,
            false,
        ))
    },
    // Gap slice Task 17 (L3): the Plugin Manager's enable switch, named.
    CommandSpec {
        class: Class::Change,
        params: PLUGINS_SET_ENABLED_PARAMS,
        ..key_only(cmd(
            "plugins.set_enabled",
            "Settings",
            "Enable Plug-in",
            None,
            false,
        ))
    },
    CommandSpec {
        class: Class::Add,
        params: MIXER_NEW_BUS_PARAMS,
        ..key_only(cmd("mixer.new_bus", "Mixer", "New Bus", None, true))
    },
    // Plan 8b Ruling 1: the composer's act alone.
    CommandSpec {
        params: MIXER_MAKE_MINE_PARAMS,
        ..key_only(cmd("mixer.make_mine", "Mixer", "Make Mine", None, true))
    },
    // Plan 8b Ruling 3: a strip's colour, previewable for Co-Producer.
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_COLOUR_PARAMS,
        ..key_only(cmd("mixer.set_colour", "Mixer", "Colour", None, true))
    },
    // Plan 8c Ruling 2: note chores with explicit values, previewable.
    CommandSpec {
        class: Class::Change,
        params: QUANTIZE_NOTES_PARAMS,
        ..key_only(cmd(
            "modify.quantize_notes",
            "Modify",
            "Quantize Notes",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: TRANSPOSE_NOTES_PARAMS,
        ..key_only(cmd(
            "modify.transpose_notes",
            "Modify",
            "Transpose Notes",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: VELOCITY_NOTES_PARAMS,
        ..key_only(cmd(
            "modify.velocity_notes",
            "Modify",
            "Change Velocity",
            None,
            true,
        ))
    },
    // Gap slice Task 9 (H9): the rest of the explicit note family.
    CommandSpec {
        class: Class::Change,
        params: MODIFY_MOVE_NOTES_PARAMS,
        ..key_only(cmd("modify.move_notes", "Modify", "Move Notes", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MODIFY_LENGTH_NOTES_PARAMS,
        ..key_only(cmd(
            "modify.length_notes",
            "Modify",
            "Change Note Length",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MODIFY_HUMANIZE_NOTES_PARAMS,
        ..key_only(cmd(
            "modify.humanize_notes",
            "Modify",
            "Humanize Notes",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MODIFY_THIN_NOTES_PARAMS,
        ..key_only(cmd("modify.thin_notes", "Modify", "Thin Notes", None, true))
    },
    // Gap slice Task 10 (H4, L7): sequences. New and Duplicate are adds.
    CommandSpec {
        class: Class::Add,
        params: SEQUENCE_NEW_PARAMS,
        ..key_only(cmd("sequence.new", "Sequence", "New Sequence", None, true))
    },
    CommandSpec {
        class: Class::Add,
        params: SEQUENCE_DUPLICATE_PARAMS,
        ..key_only(cmd(
            "sequence.duplicate",
            "Sequence",
            "Duplicate Sequence",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SEQUENCE_RENAME_PARAMS,
        ..key_only(cmd(
            "sequence.rename",
            "Sequence",
            "Rename Sequence",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: SEQUENCE_DELETE_PARAMS,
        ..key_only(cmd(
            "sequence.delete",
            "Sequence",
            "Delete Sequence",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SEQUENCE_COMMENT_PARAMS,
        ..key_only(cmd(
            "sequence.set_comment",
            "Sequence",
            "Set Sequence Comment",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SEQUENCE_KEY_SLOT_PARAMS,
        ..key_only(cmd(
            "sequence.set_key_slot",
            "Sequence",
            "Set Keyboard Slot",
            None,
            true,
        ))
    },
    // Gap slice Task 14 (M11): a reference by its event.
    CommandSpec {
        class: Class::Change,
        params: SET_REFERENCE_PARAMS,
        ..key_only(cmd(
            "sequence.set_reference",
            "Sequence",
            "Set Reference Parameters",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: REFERENCE_PARAMS,
        ..key_only(cmd(
            "sequence.make_private_copy",
            "Sequence",
            "Make Private Copy",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: REFERENCE_PARAMS,
        ..key_only(cmd(
            "sequence.flatten",
            "Sequence",
            "Flatten Reference",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: RE_POINT_PARAMS,
        ..key_only(cmd(
            "sequence.re_point",
            "Sequence",
            "Re-point Reference",
            None,
            true,
        ))
    },
    // Gap slice Task 15 (M3, M6, L1): media, song info and the click.
    CommandSpec {
        class: Class::Remove,
        params: MEDIA_REMOVE_PARAMS,
        ..key_only(cmd("media.remove", "Media", "Remove Media", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: SONG_INFO_PARAMS,
        ..key_only(cmd(
            "file.set_song_info",
            "File",
            "Set Song Info",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_CLICK_PARAMS,
        ..key_only(cmd(
            "transport.set_click",
            "Transport",
            "Set Click",
            None,
            true,
        ))
    },
    // Plan 8c Ruling 4: markers; a rename or removal is previewable.
    CommandSpec {
        class: Class::Add,
        params: MARKER_ADD_PARAMS,
        ..key_only(cmd("marker.add", "Transport", "Add Marker", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MARKER_RENAME_PARAMS,
        ..key_only(cmd(
            "marker.rename",
            "Transport",
            "Rename Marker",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: MARKER_REMOVE_PARAMS,
        ..key_only(cmd(
            "marker.remove",
            "Transport",
            "Remove Marker",
            None,
            true,
        ))
    },
    // Gap slice Task 11 (H5): a tempo point, meter entry or marker by its
    // place, for Co-Producer and the channel.
    CommandSpec {
        class: Class::Change,
        params: MARKER_MOVE_PARAMS,
        ..key_only(cmd("marker.move", "Transport", "Move Marker", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_TEMPO_PARAMS,
        ..key_only(cmd(
            "transport.set_tempo",
            "Transport",
            "Change Tempo",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_METER_PARAMS,
        ..key_only(cmd(
            "transport.set_meter",
            "Transport",
            "Change Meter",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: MAP_REMOVE_PARAMS,
        ..key_only(cmd(
            "transport.remove_tempo",
            "Transport",
            "Remove Tempo Change",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: MAP_REMOVE_PARAMS,
        ..key_only(cmd(
            "transport.remove_meter",
            "Transport",
            "Remove Meter Change",
            None,
            true,
        ))
    },
    // Plan 8d Ruling 1: Co-Producer's mixer edits, each previewable, and
    // a new track on a plug-in instrument.
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_STRIP_PARAMS,
        ..key_only(cmd("mixer.set_strip", "Mixer", "Set Strip", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_OUTPUT_PARAMS,
        ..key_only(cmd(
            "mixer.set_output",
            "Mixer",
            "Set Strip Output",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_ADD_SEND_PARAMS,
        ..key_only(cmd("mixer.add_send", "Mixer", "Add Send", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_SEND_PARAMS,
        ..key_only(cmd("mixer.set_send", "Mixer", "Set Send", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: MIXER_REMOVE_SEND_PARAMS,
        ..key_only(cmd("mixer.remove_send", "Mixer", "Remove Send", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_ADD_INSERT_PARAMS,
        ..key_only(cmd("mixer.add_insert", "Mixer", "Add Insert", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: MIXER_SLOT_PARAMS,
        ..key_only(cmd(
            "mixer.remove_insert",
            "Mixer",
            "Remove Insert",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_MOVE_INSERT_PARAMS,
        ..key_only(cmd("mixer.move_insert", "Mixer", "Move Insert", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_BYPASS_PARAMS,
        ..key_only(cmd(
            "mixer.set_bypass",
            "Mixer",
            "Bypass Insert",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_EQ_PARAMS,
        ..key_only(cmd("mixer.set_eq", "Mixer", "Set EQ", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_SIDECHAIN_PARAMS,
        ..key_only(cmd(
            "mixer.set_sidechain",
            "Mixer",
            "Set Sidechain",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_REPLACE_INSERT_PARAMS,
        ..key_only(cmd(
            "mixer.replace_insert",
            "Mixer",
            "Replace Insert",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: MIXER_SET_PARAM_PARAMS,
        ..key_only(cmd(
            "mixer.set_param",
            "Mixer",
            "Set Plug-in Parameter",
            None,
            true,
        ))
    },
    // Plugin-suite Task 6: one undo step, every value of the preset.
    CommandSpec {
        class: Class::Change,
        params: MIXER_LOAD_PRESET_PARAMS,
        help: "Loads a factory preset or one of your own into a plug-in, as one undo step.",
        ..key_only(cmd("mixer.load_preset", "Mixer", "Load Preset", None, true))
    },
    CommandSpec {
        class: Class::Add,
        params: SAVE_PRESET_PARAMS,
        dialogs: PRESET_DIALOGS[0],
        help: "Saves a plug-in's sound as a preset of your own. The preset is kept with the app, not in the song: it stays when the song or a request is undone.",
        ..key_only(cmd("mixer.save_preset", "Mixer", "Save Preset", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: RENAME_PRESET_PARAMS,
        dialogs: PRESET_DIALOGS[1],
        help: "Renames one of your own presets. Undo does not bring the old name back.",
        ..key_only(cmd(
            "mixer.rename_preset",
            "Mixer",
            "Rename Preset",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: DELETE_PRESET_PARAMS,
        dialogs: PRESET_DIALOGS[2],
        help: "Moves one of your own presets to the Trash.",
        ..key_only(cmd(
            "mixer.delete_preset",
            "Mixer",
            "Delete Preset",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: MIXER_REMOVE_BUS_PARAMS,
        ..key_only(cmd("mixer.remove_bus", "Mixer", "Remove Bus", None, true))
    },
    // Groups-vcas-transport: fader groups. Group and Ungroup were Mixer
    // menu items (Ruling 12); the Mixer menu went (mixer channel menu
    // slice): they live in the channel name menu and the keys.
    CommandSpec {
        class: Class::Add,
        params: NEW_GROUP_PARAMS,
        help: "Makes a fader group. From a key or the channel menu: of the selected strips.",
        ..key_only(cmd("mixer.new_group", "Mixer", "Group", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: RENAME_GROUP_PARAMS,
        ..key_only(cmd(
            "mixer.rename_group",
            "Mixer",
            "Rename Group",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: GROUP_COLOUR_PARAMS,
        ..key_only(cmd(
            "mixer.set_group_colour",
            "Mixer",
            "Group Colour",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: GROUP_STRIPS_PARAMS,
        ..key_only(cmd(
            "mixer.add_to_group",
            "Mixer",
            "Add to Group",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: GROUP_STRIPS_PARAMS,
        ..key_only(cmd(
            "mixer.remove_from_group",
            "Mixer",
            "Remove from Group",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: GROUP_LINKS_PARAMS,
        ..key_only(cmd(
            "mixer.set_group_links",
            "Mixer",
            "Group Links",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Remove,
        params: GROUP_ONLY_PARAMS,
        help: "Deletes a fader group; its strips keep their levels. From a key or the channel menu: the group every selected strip is in.",
        ..key_only(cmd("mixer.delete_group", "Mixer", "Ungroup", None, true))
    },
    // Groups-vcas-transport: VCAs. New VCA lives in the channel name menu,
    // the mixer bar (Add VCA) and the keys.
    CommandSpec {
        class: Class::Add,
        params: NEW_VCA_PARAMS,
        help: "Makes a VCA. From a key, the channel menu or Add VCA: of the selected strips (none selected: an empty VCA).",
        ..key_only(cmd("mixer.new_vca", "Mixer", "New VCA", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: RENAME_VCA_PARAMS,
        ..key_only(cmd("mixer.rename_vca", "Mixer", "Rename VCA", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: VCA_COLOUR_PARAMS,
        ..key_only(cmd(
            "mixer.set_vca_colour",
            "Mixer",
            "VCA Colour",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: VCA_STRIPS_PARAMS,
        help: "Assigns strips to a VCA. From a key: the selected strips, the VCA picked from a menu at the channel.",
        ..key_only(cmd(
            "mixer.assign_vca",
            "Mixer",
            "Assign to VCA",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: VCA_STRIPS_PARAMS,
        help: "Takes strips out of a VCA. From a key: the selected strips, the VCA picked from a menu at the channel.",
        ..key_only(cmd(
            "mixer.unassign_vca",
            "Mixer",
            "Remove from VCA",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_VCA_PARAMS,
        ..key_only(cmd("mixer.set_vca", "Mixer", "Set VCA", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: VCA_ONLY_PARAMS,
        ..key_only(cmd("mixer.delete_vca", "Mixer", "Delete VCA", None, true))
    },
    // A meter, not the song.
    CommandSpec {
        class: Class::Read,
        help: "Starts the master's loudness readings afresh. Each Play does too. `state.get mixer` gives the readings.",
        ..key_only(cmd(
            "mixer.reset_loudness",
            "Mixer",
            "Reset Loudness",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: SET_INSTRUMENT_PARAMS,
        ..key_only(cmd(
            "track.set_instrument",
            "Track",
            "Set Track Instrument",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Add,
        params: NEW_PLUGIN_INSTRUMENT_PARAMS,
        ..key_only(cmd(
            "track.new_plugin_instrument",
            "Track",
            "New Plug-in Instrument Track",
            None,
            true,
        ))
    },
    // Plan 8a Ruling 10: the Co-Producer switch, for the e2e.
    CommandSpec {
        params: CO_PRODUCER_SWITCH_PARAMS,
        ..key_only(cmd(
            "settings.co_producer",
            "Settings",
            "Co-Producer",
            None,
            false,
        ))
    },
    // Plan 8b Ruling 11: the e2e's answer to VizDAW's approval sheet,
    // only with VIZDAW_TEST_HOOKS=1 and never on the Co-Producer socket.
    CommandSpec {
        params: CO_PRODUCER_ANSWER_PARAMS,
        ..key_only(cmd(
            "settings.co_producer_answer",
            "Settings",
            "Answer Co-Producer Approval",
            None,
            true,
        ))
    },
    // Plan 8a Ruling 9: a saved copy opens as a project of its own.
    CommandSpec {
        params: OPEN_COPY_PARAMS,
        dialogs: &[DialogSpec {
            name: "Open",
            when: "always",
            always: true,
            answered_by: &["path"],
        }],
        ..cmd(
            "file.open_copy",
            "File",
            "Open Co-Producer Copy…",
            None,
            false,
        )
    },
    // Plan 8f Ruling 1: the composer's own time-record settings, refused
    // to Co-Producer by class.
    CommandSpec {
        params: METRICS_SWITCH_PARAMS,
        ..key_only(cmd(
            METRICS_SETTING,
            "Settings",
            "Count Where My Time Goes",
            None,
            false,
        ))
    },
    key_only(cmd(
        DELETE_TIME_RECORDS,
        "Settings",
        "Delete All Time Records",
        None,
        false,
    )),
    // The looper (looper design, "Commands").
    CommandSpec {
        class: Class::Outward,
        params: looper::PRESS,
        help: "Loop 1's button: records it, ends the recording, adds a layer or plays it.",
        ..key_only(cmd("looper.loop_1", "Looper", "Loop 1", None, true))
    },
    CommandSpec {
        class: Class::Outward,
        params: looper::PRESS,
        help: "Loop 2's button, as Loop 1's.",
        ..key_only(cmd("looper.loop_2", "Looper", "Loop 2", None, true))
    },
    CommandSpec {
        class: Class::Outward,
        params: looper::PRESS,
        help: "Stops both loops.",
        ..key_only(cmd("looper.stop", "Looper", "Stop Loops", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: looper::ONE_LOOP,
        ..key_only(cmd("looper.clear", "Looper", "Clear Loop", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: looper::PRESS,
        ..key_only(cmd(
            "looper.clear_all",
            "Looper",
            "Clear Both Loops",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::ONE_LOOP,
        help: "Takes back the loop's newest layer.",
        ..key_only(cmd("looper.undo_layer", "Looper", "Undo Layer", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::ONE_LOOP,
        help: "Brings back the layer that was undone last.",
        ..key_only(cmd("looper.redo_layer", "Looper", "Redo Layer", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::ONE_LOOP,
        help: "Turns Reverse on or off.",
        ..key_only(cmd("looper.reverse", "Looper", "Reverse Loop", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::ONE_LOOP,
        help: "Turns half speed on or off.",
        ..key_only(cmd("looper.half", "Looper", "Half Speed", None, true))
    },
    CommandSpec {
        class: Class::Add,
        params: looper::TO_TRACK,
        help: "Puts the loop on a new track.",
        ..key_only(cmd(
            "looper.to_track",
            "Looper",
            "Loop to Track",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::SET_LENGTH,
        help: "The length of a loop that is empty.",
        ..key_only(cmd(
            "looper.set_length",
            "Looper",
            "Set Loop Length",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::SET_LEVEL,
        ..key_only(cmd(
            "looper.set_level",
            "Looper",
            "Set Loop Level",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::SET_OPTION,
        ..key_only(cmd(
            "looper.set_option",
            "Looper",
            "Set Looper Option",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::SET_OUTPUT,
        help: "Where the loop goes: on through its channel, to Master or to a bus.",
        ..key_only(cmd(
            "looper.set_output",
            "Looper",
            "Set Loop Output",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: looper::ONE_LOOP,
        help: "Sends the loop to the next output of its menu.",
        ..key_only(cmd(
            "looper.next_output",
            "Looper",
            "Next Loop Output",
            None,
            true,
        ))
    },
    // Patterns (step sequencer design, "Commands").
    CommandSpec {
        class: Class::Read,
        params: pattern::ONE_REGION,
        help: "A pattern's name, swing and rows, each with its steps as pattern.set_steps takes them, and after how many beats the rows start together again.",
        ..key_only(cmd("pattern.get", "Pattern", "Show Pattern", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::CREATE,
        help: "A region with an empty pattern: the track's drum rows, or kick, snare and hi-hat, with 16 steps each.",
        ..key_only(cmd(
            "pattern.create",
            "Pattern",
            "Create Pattern",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::SET_STEPS,
        help: "Gives a row's steps, all at once.",
        ..key_only(cmd(
            "pattern.set_steps",
            "Pattern",
            "Change Steps",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::SET_ROW,
        help: "A row's name, note, steps, step size, hit length and mute.",
        ..key_only(cmd("pattern.set_row", "Pattern", "Change Row", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::ADD_ROW,
        help: "Adds an empty row of 16 steps at the end of the pattern.",
        ..key_only(cmd("pattern.add_row", "Pattern", "Add Row", None, true))
    },
    CommandSpec {
        class: Class::Remove,
        params: pattern::ONE_ROW,
        help: "Removes a row and its hits; the last row stays.",
        ..key_only(cmd(
            "pattern.remove_row",
            "Pattern",
            "Remove Row",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::ONE_ROW,
        help: "Moves a row one place up.",
        ..key_only(cmd("pattern.row_up", "Pattern", "Move Row Up", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::ONE_ROW,
        help: "Moves a row one place down.",
        ..key_only(cmd(
            "pattern.row_down",
            "Pattern",
            "Move Row Down",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::SPREAD,
        help: "Places a number of hits in a row as evenly as they go.",
        ..key_only(cmd("pattern.spread", "Pattern", "Spread Hits", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::TURN,
        help: "Moves a row's steps earlier or later, round the row.",
        ..key_only(cmd("pattern.turn", "Pattern", "Turn Row", None, true))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::SET_SWING,
        help: "How late the off-beat sixteenths of the pattern play.",
        ..key_only(cmd(
            "pattern.set_swing",
            "Pattern",
            "Change Swing",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::ONE_REGION,
        help: "Makes the pattern an ordinary MIDI region with the notes it plays.",
        ..key_only(cmd(
            "pattern.to_notes",
            "Pattern",
            "Convert to Notes",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Change,
        params: pattern::FROM_NOTES,
        help: "Makes a MIDI region's notes a pattern; the preview says what has to move. Notes hidden by the region's edges are removed.",
        ..key_only(cmd(
            "pattern.from_notes",
            "Pattern",
            "Make Pattern",
            None,
            true,
        ))
    },
    // What the Step Editor does with the selected step and row.
    CommandSpec {
        class: Class::Read,
        params: pattern::SELECT,
        help: "Selects a row and a step in the Step Editor, and opens the pattern there if it is not open.",
        ..key_only(cmd("pattern.select", "Pattern", "Select Step", None, true))
    },
    CommandSpec {
        class: Class::Read,
        help: "Selects the row below in the Step Editor.",
        ..editor_key(
            "↓",
            cmd("pattern.next_row", "Pattern", "Next Row", None, true),
        )
    },
    CommandSpec {
        class: Class::Read,
        help: "Selects the row above in the Step Editor.",
        ..editor_key(
            "↑",
            cmd(
                "pattern.previous_row",
                "Pattern",
                "Previous Row",
                None,
                true,
            ),
        )
    },
    CommandSpec {
        class: Class::Read,
        help: "Selects the next step of the row, from the last one the first.",
        ..editor_key(
            "→",
            cmd("pattern.next_step", "Pattern", "Next Step", None, true),
        )
    },
    CommandSpec {
        class: Class::Read,
        help: "Selects the step before, from the first one the last.",
        ..editor_key(
            "←",
            cmd(
                "pattern.previous_step",
                "Pattern",
                "Previous Step",
                None,
                true,
            ),
        )
    },
    CommandSpec {
        class: Class::Read,
        help: "Shows the pattern's next bar in the Step Editor.",
        ..key_only(cmd("pattern.next_bar", "Pattern", "Next Bar", None, true))
    },
    CommandSpec {
        class: Class::Read,
        help: "Shows the pattern's bar before in the Step Editor.",
        ..key_only(cmd(
            "pattern.previous_bar",
            "Pattern",
            "Previous Bar",
            None,
            true,
        ))
    },
    CommandSpec {
        class: Class::Read,
        params: pattern::SHOW_REPEATS,
        help: "Shows the selected row's repeats under the steps instead of its velocity.",
        ..key_only(cmd(
            "pattern.show_repeats",
            "Pattern",
            "Show Repeats",
            None,
            true,
        ))
    },
    CommandSpec {
        help: "Turns the selected step on or off.",
        ..editor_key(
            "Return",
            cmd("pattern.toggle_step", "Pattern", "Toggle Step", None, true),
        )
    },
    CommandSpec {
        help: "Makes the selected step louder by 5.",
        ..editor_key(
            "⇧↑",
            cmd("pattern.velocity_up", "Pattern", "Velocity Up", None, true),
        )
    },
    CommandSpec {
        help: "Makes the selected step softer by 5.",
        ..editor_key(
            "⇧↓",
            cmd(
                "pattern.velocity_down",
                "Pattern",
                "Velocity Down",
                None,
                true,
            ),
        )
    },
    CommandSpec {
        help: "Gives the selected step one more repeat, up to 8.",
        ..editor_key(
            "⇧→",
            cmd("pattern.repeats_up", "Pattern", "More Repeats", None, true),
        )
    },
    CommandSpec {
        help: "Gives the selected step one repeat less.",
        ..editor_key(
            "⇧←",
            cmd(
                "pattern.repeats_down",
                "Pattern",
                "Fewer Repeats",
                None,
                true,
            ),
        )
    },
    CommandSpec {
        help: "Gives the selected row one step more, up to 64.",
        ..key_only(cmd("pattern.longer", "Pattern", "Longer Row", None, true))
    },
    CommandSpec {
        help: "Takes the selected row's last step away.",
        ..key_only(cmd("pattern.shorter", "Pattern", "Shorter Row", None, true))
    },
    CommandSpec {
        help: "Gives the selected row the next step size, from the shortest the longest.",
        ..key_only(cmd(
            "pattern.next_size",
            "Pattern",
            "Next Step Size",
            None,
            true,
        ))
    },
    CommandSpec {
        params: pattern::RENAME_ROW,
        dialogs: &[DialogSpec {
            name: "Rename Row",
            when: "always",
            always: true,
            answered_by: &["name"],
        }],
        help: "Names the selected row.",
        ..key_only(cmd(
            "pattern.rename_row",
            "Pattern",
            "Rename Row",
            None,
            true,
        ))
    },
    CommandSpec {
        params: pattern::CHANGE_NOTE,
        dialogs: &[DialogSpec {
            name: "Change Note",
            when: "always",
            always: true,
            answered_by: &["note"],
        }],
        help: "Changes the note the selected row plays.",
        ..key_only(cmd(
            "pattern.change_note",
            "Pattern",
            "Change Note",
            None,
            true,
        ))
    },
    CommandSpec {
        params: pattern::HIT_LENGTH,
        dialogs: &[DialogSpec {
            name: "Hit Length",
            when: "always",
            always: true,
            answered_by: &["percent"],
        }],
        help: "Changes how long the selected row's hits are.",
        ..key_only(cmd(
            "pattern.hit_length",
            "Pattern",
            "Hit Length",
            None,
            true,
        ))
    },
    CommandSpec {
        help: "Mutes the selected row, or lets it play again.",
        ..key_only(cmd("pattern.mute_row", "Pattern", "Mute Row", None, true))
    },
    CommandSpec {
        help: "One hit less for Spread Hits to place in the selected row.",
        ..key_only(cmd(
            "pattern.fewer_hits",
            "Pattern",
            "Fewer Hits",
            None,
            true,
        ))
    },
    CommandSpec {
        help: "One hit more for Spread Hits to place in the selected row.",
        ..key_only(cmd("pattern.more_hits", "Pattern", "More Hits", None, true))
    },
    CommandSpec {
        help: "One percent more swing, up to 75.",
        ..key_only(cmd("pattern.swing_up", "Pattern", "More Swing", None, true))
    },
    CommandSpec {
        help: "One percent less swing, down to 50.",
        ..key_only(cmd(
            "pattern.swing_down",
            "Pattern",
            "Less Swing",
            None,
            true,
        ))
    },
    pad_step("pattern.step_1", "Step 1"),
    pad_step("pattern.step_2", "Step 2"),
    pad_step("pattern.step_3", "Step 3"),
    pad_step("pattern.step_4", "Step 4"),
    pad_step("pattern.step_5", "Step 5"),
    pad_step("pattern.step_6", "Step 6"),
    pad_step("pattern.step_7", "Step 7"),
    pad_step("pattern.step_8", "Step 8"),
    pad_step("pattern.step_9", "Step 9"),
    pad_step("pattern.step_10", "Step 10"),
    pad_step("pattern.step_11", "Step 11"),
    pad_step("pattern.step_12", "Step 12"),
    pad_step("pattern.step_13", "Step 13"),
    pad_step("pattern.step_14", "Step 14"),
    pad_step("pattern.step_15", "Step 15"),
    pad_step("pattern.step_16", "Step 16"),
];

/// What the song holds of the features the app does not offer yet: their
/// commands and manual pages show beside it only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InSong {
    /// It has a pattern.
    pub pattern: bool,
}

impl InSong {
    /// Every one of them.
    pub const ALL: InSong = InSong { pattern: true };

    /// Whether lists leave command `id` out.
    pub fn hides(self, id: &str) -> bool {
        crate::track_flags::is_hidden(id) || pattern::is_hidden(id, self.pattern)
    }

    /// Whether a key or a button may be given command `id`.
    pub fn offers_key(self, id: &str) -> bool {
        !self.hides(id) && !pattern::needs_targets(id)
    }
}

/// The command with `id`.
pub fn find(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// Checks `params` against `spec`: no unknown or missing parameter, every
/// value of its type, and an always-opened dialog answered.
pub fn validate_args(
    spec: &CommandSpec,
    params: &Map<String, Value>,
) -> Result<Vec<(String, ArgValue)>, ControlError> {
    let p = Params::new(spec.id, params);
    let names: Vec<&str> = spec.params.iter().map(|s| s.name).collect();
    p.only(&names)?;
    let mut out = Vec::new();
    for s in spec.params {
        let v = match s.kind {
            ParamKind::Text => p
                .opt_str(s.name, text_limit(spec.id, s.name))?
                .map(ArgValue::Text),
            ParamKind::Path(ext) => p
                .opt_path(s.name, ext)?
                .map(|path| ArgValue::Text(path.to_string_lossy().into_owned())),
            ParamKind::Flag => p.opt_bool(s.name)?.map(ArgValue::Flag),
            ParamKind::Int { min, max } => p.opt_int(s.name, min, max)?.map(ArgValue::Int),
            ParamKind::IntOrNull { min, max } => {
                p.opt_int_or_null(s.name, min, max)?.map(|v| match v {
                    Some(i) => ArgValue::Int(i),
                    None => ArgValue::Text(NULL_TEXT.to_string()),
                })
            }
            ParamKind::File => p
                .opt_file(s.name)?
                .map(|path| ArgValue::Text(path.to_string_lossy().into_owned())),
            ParamKind::Choice(values) => match p.opt_str(s.name, MAX_PATH)? {
                None => None,
                Some(v) if values.contains(&v.as_str()) => Some(ArgValue::Text(v)),
                Some(_) => {
                    return Err(p.error(format!(
                        "`{}` must be one of {}",
                        s.name,
                        values.join(", ")
                    )));
                }
            },
            ParamKind::ChoiceOrPrefixed { values, prefix } => match p.opt_str(s.name, MAX_PATH)? {
                None => None,
                Some(v)
                    if values.contains(&v.as_str())
                        || v.strip_prefix(prefix).is_some_and(is_slug) =>
                {
                    Some(ArgValue::Text(v))
                }
                Some(_) => {
                    return Err(p.error(format!(
                        "`{}` must be one of {}, or {prefix}name (lowercase letters, digits and hyphens)",
                        s.name,
                        values.join(", ")
                    )));
                }
            },
        };
        match v {
            Some(v) => out.push((s.name.to_string(), v)),
            None if s.required => return Err(p.error(format!("missing `{}`", s.name))),
            None => {}
        }
    }
    if spec.id == "destination.set_midi_mix"
        && !["volume", "pan", "mute"]
            .iter()
            .any(|k| out.iter().any(|(n, _)| n == k))
    {
        return Err(p.error("give at least one of `volume`, `pan` and `mute`"));
    }
    help_rules(&p, spec.id, &out)?;
    destination_rules(&p, spec.id, &out)?;
    mixer_rules(&p, spec.id, &out)?;
    group_rules(&p, spec.id, &out)?;
    if spec.id == "file.set_song_info"
        && !SONG_INFO_FIELDS
            .iter()
            .any(|k| out.iter().any(|(n, _)| n == k))
    {
        return Err(p.error(SONG_INFO_NEEDS));
    }
    if spec.id == "transport.set_click" {
        if !["on", "level_db", "mode"]
            .iter()
            .any(|k| out.iter().any(|(n, _)| n == k))
        {
            return Err(p.error(SET_CLICK_NEEDS));
        }
        if let Some(t) = text_arg(&out, "level_db") {
            let (min, max) = CLICK_LEVEL_DB;
            decimal(t, min, max).map_err(|m| p.error(format!("`level_db` {m}")))?;
        }
    }
    if spec.id == "transport.set_click_level"
        && let Some(t) = text_arg(&out, "level_db")
    {
        let (min, max) = CLICK_LEVEL_DB;
        decimal(t, min, max).map_err(|m| p.error(format!("`level_db` {m}")))?;
    }
    if spec.id == "file.import_stems"
        && let Some(t) = text_arg(&out, "tempo")
    {
        stems_tempo(t).map_err(|m| p.error(format!("`tempo` {m}")))?;
    }
    if spec.id == "selection.set" {
        if let Some(t) = text_arg(&out, "lanes") {
            id_text_list(t, crate::co_producer::MAX_IDS)
                .map_err(|m| p.error(format!("`lanes`: {m}")))?;
        }
        if let Some(t) = text_arg(&out, "events") {
            id_text_list(t, SELECTION_EVENTS_MAX).map_err(|m| p.error(format!("`events`: {m}")))?;
        }
        match (int_arg(&out, "start"), int_arg(&out, "end")) {
            (None, None) => {}
            (Some(start), Some(end)) if end > start => {}
            (Some(_), Some(_)) => return Err(p.error("`end` must be after `start`")),
            _ => return Err(p.error("give `start` and `end` together, or neither")),
        }
    }
    if matches!(spec.id, "track.bounce_in_place" | "region.bounce_in_place") {
        for name in ["lanes", "events"] {
            if let Some(t) = text_arg(&out, name) {
                id_text_list(t, crate::co_producer::MAX_IDS)
                    .map_err(|m| p.error(format!("`{name}`: {m}")))?;
            }
        }
        if int_arg(&out, "lane").is_some() && text_arg(&out, "lanes").is_some() {
            return Err(p.error("give `lane` or `lanes`, not both"));
        }
    }
    chore_rules(&p, spec.id, &mut out)?;
    creative_rules(&p, spec.id, &out)?;
    let wrong = looper::problem(spec.id, &out).or_else(|| pattern::problem(spec.id, &out));
    if let Some(m) = wrong {
        return Err(p.error(m));
    }
    for d in spec.dialogs.iter().filter(|d| d.always) {
        if !d.answered_by.iter().any(|a| p.has(a)) {
            return Err(ControlError::dialog(d.name, d.answered_by));
        }
    }
    Ok(out)
}

/// Whether a Help search query is over [`crate::manual::QUERY_MAX`]
/// characters.
fn long_query(q: &str) -> bool {
    q.chars().count() > crate::manual::QUERY_MAX
}

/// The Help commands' arguments name real things (spec ruling 5).
fn help_rules(p: &Params, id: &str, out: &[(String, ArgValue)]) -> Result<(), ControlError> {
    let text = |name: &str| {
        out.iter().find_map(|(n, v)| match v {
            ArgValue::Text(t) if n == name => Some(t.as_str()),
            _ => None,
        })
    };
    match id {
        "help.show" | "keys.edit" => {
            let unknown = |c: &&str| find(c).is_none() || crate::track_flags::is_hidden(c);
            if let Some(c) = text("command").filter(unknown) {
                return Err(p.error(format!("no command \"{c}\" (see commands.list)")));
            }
        }
        "help.manual" => {
            let page = text("page");
            let (slug, anchor) = match page.and_then(|pg| pg.split_once('#')) {
                Some((s, a)) => (s, Some(a)),
                None => (page.unwrap_or(""), None),
            };
            let found = page.is_none()
                || crate::manual::page(slug).is_some_and(|pg| {
                    anchor.is_none_or(|a| pg.sections.iter().any(|s| s.anchor == a))
                });
            if !found {
                return Err(p.error(format!("no manual page \"{}\"", page.unwrap_or(""))));
            }
        }
        "help.search" if text("query").is_some_and(long_query) => {
            return Err(p.error(format!(
                "`query` is longer than {} characters",
                crate::manual::QUERY_MAX
            )));
        }
        _ => {}
    }
    Ok(())
}

/// The longest text parameter `name` of command `id` takes, in
/// characters: [`MAX_STRING`], but a point list's own limit (plan 8e
/// Ruling 1; [`point_list`] counts its bytes), and [`NOTE_TEXT_MAX`] for
/// the MIDI writes' note and point lists (gap slice Task 8).
fn text_limit(id: &str, name: &str) -> usize {
    if matches!(
        (id, name),
        ("midi.write_notes", "notes") | ("midi.write_controller", "points")
    ) {
        NOTE_TEXT_MAX
    } else if CREATIVE_IDS.contains(&id) && name == "points" {
        LIST_TEXT_MAX
    } else {
        MAX_STRING
    }
}

/// Plan 8e Ruling 1's rules across parameters, for both sockets: the
/// target's grammar, `end` after `start`, and the point list within them.
fn creative_rules(
    p: &Params<'_>,
    id: &str,
    out: &[(String, ArgValue)],
) -> Result<(), ControlError> {
    if !CREATIVE_IDS.contains(&id) {
        return Ok(());
    }
    if let Some(t) = text_arg(out, "target") {
        automation_target(t).map_err(|m| p.error(format!("`target` {m}")))?;
    }
    let (Some(start), Some(end)) = (int_arg(out, "start"), int_arg(out, "end")) else {
        return Err(p.error("give `start` and `end`"));
    };
    if end <= start {
        return Err(p.error("`end` must be after `start`"));
    }
    if let Some(t) = text_arg(out, "points") {
        point_list(t, start as u64, end as u64).map_err(|m| p.error(m))?;
    }
    if let Some(t) = text_arg(out, "shape")
        && !SHAPE_NAMES.contains(&t)
    {
        return Err(p.error(SHAPE_REFUSED));
    }
    if let Some(t) = text_arg(out, "amount")
        && !AMOUNT_NAMES.contains(&t)
    {
        return Err(p.error(AMOUNT_REFUSED));
    }
    Ok(())
}

fn int_arg(out: &[(String, ArgValue)], name: &str) -> Option<i64> {
    out.iter().find_map(|(n, v)| match v {
        ArgValue::Int(i) if n == name => Some(*i),
        _ => None,
    })
}

fn text_arg<'a>(out: &'a [(String, ArgValue)], name: &str) -> Option<&'a str> {
    out.iter().find_map(|(n, v)| match v {
        ArgValue::Text(t) if n == name => Some(t.as_str()),
        _ => None,
    })
}

/// Plan 8c Rulings 2 and 4's rules across parameters: a note chore's
/// `lanes` list, its `start`/`end` pair and its values, a marker's name
/// (stored trimmed), and Insert Tempo and Meter Change's `bpm` and `meter`
/// (slice s88 Task 10b).
fn chore_rules(
    p: &Params<'_>,
    id: &str,
    out: &mut [(String, ArgValue)],
) -> Result<(), ControlError> {
    let note_chore = id.starts_with("modify.") && id.ends_with("_notes");
    if note_chore {
        if let Some(lanes) = text_arg(out, "lanes") {
            crate::co_producer::id_list(lanes).map_err(|m| p.error(format!("`lanes`: {m}")))?;
        }
        match (int_arg(out, "start"), int_arg(out, "end")) {
            (None, None) => {}
            (Some(start), Some(end)) if end > start => {}
            (Some(_), Some(_)) => return Err(p.error("`end` must be after `start`")),
            _ => return Err(p.error("give `start` and `end` together, or neither")),
        }
    }
    if id == "modify.transpose_notes" && int_arg(out, "semitones") == Some(0) {
        return Err(p.error("`semitones` must not be 0"));
    }
    if id == "modify.quantize_notes"
        && let Some(t) = text_arg(out, "groove")
    {
        let offsets =
            crate::co_producer::whole_numbers(t).map_err(|m| p.error(format!("`groove`: {m}")))?;
        if !(1..=16).contains(&offsets.len()) || offsets.iter().any(|o| o.abs() > 15_360) {
            return Err(
                p.error("`groove` is 1 to 16 offsets, each within 15360 ticks of its grid line")
            );
        }
    }
    if id == "modify.humanize_notes"
        && int_arg(out, "timing_ticks") == Some(0)
        && int_arg(out, "velocity") == Some(0)
    {
        return Err(p.error("give a `timing_ticks` or a `velocity` above 0"));
    }
    if id == "modify.move_notes" && int_arg(out, "ticks") == Some(0) {
        return Err(p.error("`ticks` must not be 0"));
    }
    if id == "modify.length_notes" {
        let amount = int_arg(out, "amount");
        let ok = match (text_arg(out, "op"), amount) {
            (Some("set"), Some(a)) => a >= 1,
            (Some("add"), Some(a)) => a != 0,
            (Some("scale"), Some(a)) => (10..=400).contains(&a),
            (Some("legato"), None) => true,
            _ => false,
        };
        if !ok {
            return Err(p.error(
                "`amount` must be 1 or more for set, not 0 for add, 10 to 400 for scale, and absent for legato",
            ));
        }
    }
    if id == "modify.velocity_notes" {
        let given = [
            text_arg(out, "limit").is_some(),
            text_arg(out, "compress").is_some(),
            text_arg(out, "op").is_some() || int_arg(out, "amount").is_some(),
        ];
        if given.iter().filter(|g| **g).count() > 1 {
            return Err(p.error("give `op` and `amount`, or `limit`, or `compress`, not more"));
        }
        for name in ["limit", "compress"] {
            if let Some(t) = text_arg(out, name) {
                let pair = crate::co_producer::whole_numbers(t)
                    .map_err(|m| p.error(format!("`{name}`: {m}")))?;
                match pair.as_slice() {
                    [a, b] if (1..=127).contains(a) && (1..=127).contains(b) && a <= b => {}
                    _ => {
                        return Err(p.error(format!(
                            "`{name}` is two velocities, 1 to 127, the first not above the second"
                        )));
                    }
                }
            }
        }
    }
    if id == "modify.velocity_notes" && !out.iter().any(|(n, _)| n == "limit" || n == "compress") {
        let amount = int_arg(out, "amount").unwrap_or(0);
        let ok = match text_arg(out, "op") {
            Some("set") => (1..=127).contains(&amount),
            Some("add") => (-126..=126).contains(&amount) && amount != 0,
            Some("scale") => (10..=400).contains(&amount),
            _ => false,
        };
        if !ok {
            return Err(p.error(
                "`amount` must be 1 to 127 for set, -126 to 126 (not 0) for add, and 10 to 400 for scale",
            ));
        }
    }
    if id == "transport.set_tempo"
        && !out
            .iter()
            .any(|(n, _)| matches!(n.as_str(), "bpm" | "tick" | "shape"))
    {
        return Err(p.error(SET_TEMPO_NEEDS));
    }
    if matches!(id, "transport.insert_tempo" | "transport.set_tempo")
        && let Some(t) = text_arg(out, "bpm")
    {
        stems_tempo(t).map_err(|m| p.error(format!("`bpm` {m}")))?;
    }
    if matches!(id, "transport.insert_tempo" | "transport.set_tempo")
        && let Some(t) = text_arg(out, "shape")
        && !SHAPE_NAMES.contains(&t)
    {
        return Err(p.error(SHAPE_REFUSED));
    }
    if id == "ui.automation_lane"
        && let Some(t) = text_arg(out, "target")
    {
        automation_target(t).map_err(|m| p.error(format!("`target` {m}")))?;
    }
    if matches!(id, "transport.insert_meter" | "transport.set_meter")
        && let Some(t) = text_arg(out, "meter")
    {
        crate::starter::meter_text(t).map_err(|m| p.error(format!("`meter` {m}")))?;
    }
    if matches!(id, "marker.add" | "marker.rename") {
        for (n, v) in out.iter_mut() {
            if let (true, ArgValue::Text(t)) = (n == "name", &*v) {
                *v = ArgValue::Text(crate::request::marker_name(t).map_err(|m| p.error(m))?);
            }
        }
    }
    Ok(())
}

/// Plan 8d Rulings 1 and 3's rules across parameters, for both sockets:
/// at least one of `mixer.set_strip`'s and `mixer.set_send`'s settings,
/// decimals as [`decimal`] spells them, and a plug-in reference's shape.
fn mixer_rules(p: &Params<'_>, id: &str, out: &[(String, ArgValue)]) -> Result<(), ControlError> {
    if !MIXER_IDS.contains(&id) {
        return Ok(());
    }
    let none_of = |keys: &[&str]| !keys.iter().any(|k| out.iter().any(|(n, _)| n == k));
    if id == "mixer.set_strip" && none_of(&["gain_db", "pan", "mute", "solo"]) {
        return Err(p.error("give at least one of `gain_db`, `pan`, `mute` and `solo`"));
    }
    if id == "mixer.set_send" && none_of(&["level_db", "pre_fader", "enabled"]) {
        return Err(p.error("give at least one of `level_db`, `pre_fader` and `enabled`"));
    }
    for (name, (min, max)) in [
        ("gain_db", LEVEL_DB),
        ("level_db", LEVEL_DB),
        ("value", PARAM_VALUE),
    ] {
        if let Some(t) = text_arg(out, name) {
            decimal(t, min, max).map_err(|m| p.error(format!("`{name}` {m}")))?;
        }
    }
    if id == "mixer.set_sidechain"
        && let Some(t) = text_arg(out, "source")
        && t != NULL_TEXT
        && (t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(p.error("`source` is a strip ID or `none`"));
    }
    if let Some(t) = text_arg(out, "plugin") {
        let instrument = matches!(id, "track.set_instrument" | "track.new_plugin_instrument");
        if id == "mixer.set_eq" && t == NULL_TEXT {
            return Ok(());
        }
        plugin_ref(t, instrument).map_err(|m| p.error(format!("`plugin` {m}")))?;
    }
    Ok(())
}

/// `destination.edit_midi`'s name and port, for both sockets: 1 to 255
/// characters (the name trimmed, the port as given but not blank), no
/// control characters, as the core checks them.
fn destination_rules(
    p: &Params<'_>,
    id: &str,
    out: &[(String, ArgValue)],
) -> Result<(), ControlError> {
    if id != "destination.edit_midi" {
        return Ok(());
    }
    for (name, trim) in [("name", true), ("port", false)] {
        if let Some(t) = text_arg(out, name) {
            let v = if trim { t.trim() } else { t };
            if v.trim().is_empty() || v.chars().count() > 255 || v.chars().any(char::is_control) {
                return Err(p.error(format!(
                    "`{name}` is 1 to 255 characters, with no control characters"
                )));
            }
        }
    }
    Ok(())
}

/// The group and VCA commands' rules across parameters, for both
/// sockets: a `strips` list as [`crate::co_producer::id_list`] reads it,
/// at least one switch for `mixer.set_group_links`, at least one setting
/// for `mixer.set_vca`, and its `gain_db` as [`decimal`] spells it.
fn group_rules(p: &Params<'_>, id: &str, out: &[(String, ArgValue)]) -> Result<(), ControlError> {
    if !GROUP_IDS.contains(&id) {
        return Ok(());
    }
    if let Some(t) = text_arg(out, "strips") {
        crate::co_producer::id_list(t).map_err(|m| p.error(format!("`strips`: {m}")))?;
    }
    let none_of = |keys: &[&str]| !keys.iter().any(|k| out.iter().any(|(n, _)| n == k));
    if id == "mixer.set_group_links" && none_of(&["mute", "solo"]) {
        return Err(p.error("give at least one of `mute` and `solo`"));
    }
    if id == "mixer.set_vca" && none_of(&["gain_db", "mute", "solo", "mode"]) {
        return Err(p.error("give at least one of `gain_db`, `mute`, `solo` and `mode`"));
    }
    if let Some(t) = text_arg(out, "gain_db") {
        let (min, max) = LEVEL_DB;
        decimal(t, min, max).map_err(|m| p.error(format!("`gain_db` {m}")))?;
    }
    Ok(())
}

/// The hidden install command's ID (feature `multiq-install`).
const INSTALL_MULTIQ_ID: &str = "plugins.install_multiq";

/// `unknown_id` for a `command.run` id.
pub fn unknown(id: &str) -> ControlError {
    if id == INSTALL_MULTIQ_ID && !cfg!(feature = "multiq-install") {
        return ControlError::new(
            ErrorCode::UnknownId,
            "Installing Multi-Q for other apps is not offered in this build.",
        );
    }
    ControlError::new(
        ErrorCode::UnknownId,
        format!(
            "no menu command {:?} (see commands.list)",
            crate::protocol::truncate(id, 64)
        ),
    )
}

/// The key and modifiers of a shortcut as the registry writes it
/// (`⇧⌘S`, `⌥←`, `Space`).
pub fn shortcut_stroke(shortcut: &str) -> Option<KeyStroke> {
    let mut m = Modifiers::default();
    let mut rest = shortcut;
    loop {
        let mut chars = rest.chars();
        match chars.next() {
            Some('⇧') => m.shift = true,
            Some('⌃') => m.control = true,
            Some('⌥') => m.option = true,
            Some('⌘') => m.command = true,
            _ => break,
        }
        rest = chars.as_str();
    }
    let key = match rest {
        "Space" => "space".to_string(),
        "Return" => "return".to_string(),
        "←" => "left".to_string(),
        "→" => "right".to_string(),
        "↑" => "up".to_string(),
        "↓" => "down".to_string(),
        other => other.to_lowercase(),
    };
    named_key(&key, m).ok()
}

/// The global command whose default shortcut `stroke` is, if any
/// (control spec §5.5). Step entry's keys are not global.
pub fn command_for_stroke(stroke: &KeyStroke) -> Option<&'static str> {
    COMMANDS
        .iter()
        .filter(|c| c.context == KeyContext::Global)
        .find_map(|c| {
            let s = shortcut_stroke(c.shortcut?)?;
            (s.key_code == stroke.key_code && s.modifiers == stroke.modifiers).then_some(c.id)
        })
}

fn kind_json(k: ParamKind) -> Value {
    match k {
        ParamKind::Text => json!({"type": "string"}),
        ParamKind::Path(ext) => json!({"type": "path", "extension": ext}),
        ParamKind::Flag => json!({"type": "bool"}),
        ParamKind::Choice(values) => json!({"type": "choice", "values": values}),
        ParamKind::Int { min, max } => json!({"type": "int", "min": min, "max": max}),
        ParamKind::IntOrNull { min, max } => {
            json!({"type": "int_or_null", "min": min, "max": max})
        }
        ParamKind::File => json!({"type": "path"}),
        ParamKind::ChoiceOrPrefixed { values, prefix } => {
            json!({"type": "choice", "values": values, "or_prefixed": prefix})
        }
    }
}

/// The `commands.list` result.
pub fn list_json() -> Value {
    let commands: Vec<Value> = COMMANDS.iter().map(command_json).collect();
    json!({ "commands": commands })
}

/// One command as `commands.list` gives it, with its Co-Producer class.
pub fn command_json(c: &CommandSpec) -> Value {
    let params: Vec<Value> = c
        .params
        .iter()
        .map(|p| {
            let mut v = kind_json(p.kind);
            if let Some(o) = v.as_object_mut() {
                o.insert("name".into(), json!(p.name));
                o.insert("required".into(), json!(p.required));
                o.insert("help".into(), json!(p.help));
            }
            v
        })
        .collect();
    let dialogs: Vec<Value> = c
        .dialogs
        .iter()
        .map(|d| json!({"name": d.name, "when": d.when, "answered_by": d.answered_by}))
        .collect();
    let keys: Vec<String> = crate::bindings::default_chords(c)
        .iter()
        .map(crate::bindings::Chord::text)
        .collect();
    let mut out = json!({
        "id": c.id, "menu": c.menu, "title": c.title, "shortcut": c.shortcut,
        "keys": keys, "menu_item": c.menu_item, "context": c.context.name(),
        "document": c.document, "params": params, "dialogs": dialogs,
        "class": c.class.name(),
    });
    if !c.help.is_empty()
        && let Some(o) = out.as_object_mut()
    {
        o.insert("help".into(), json!(c.help));
    }
    out
}
