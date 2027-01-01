//! The app's actions, their key bindings and the menus.
//!
//! The menus are a [`MenuModel`] built from the command registry and the
//! front document. macOS shows it through `set_menus`; elsewhere GPUI has
//! no menu bar, and each document window draws one from the same model
//! ([`crate::menu_bar`]).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use core_control::bindings::{self, COMMAND, CONTROL, Chord, KeyPlace, Keymap, OPTION, SHIFT};
use core_control::registry;
use gpui::{Action, App, Global, KeyBinding, Menu, MenuItem, SharedString, actions};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{
    self, DESTINATION_COMMANDS, DOCUMENT_COMMANDS, DRUM_COMMANDS, MEDIA_POOL_COMMANDS,
    MIXER_COMMANDS, MODIFY_COMMANDS, REGION_COMMANDS, ROUTING_COMMANDS, TAKE_COMMANDS,
    TRANSPORT_COMMANDS, VIEW_COMMANDS,
};
use vizdaw_app::plugin_prefs::SHOW_PRESETS_FOLDER;
use vizdaw_app::references::SEQUENCE_COMMANDS;
use vizdaw_app::region_commands::SET_FADE_SHAPE;

use crate::text_input;

/// `secondary-KEY` as a static keystroke: Cmd on macOS, Ctrl elsewhere
/// (`KeyBinding::new` no longer resolves `secondary-` on this GPUI rev).
#[cfg(target_os = "macos")]
macro_rules! secondary {
    ($k:literal) => {
        concat!("cmd-", $k)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! secondary {
    ($k:literal) => {
        concat!("ctrl-", $k)
    };
}
pub(crate) use secondary;

actions!(
    vizdaw,
    [
        NewDocument,
        NewDemo,
        OpenDocument,
        Save,
        SaveAs,
        CloseWindow,
        Quit,
        OpenSettings,
        OpenAbout,
        OpenPluginManager,
        OpenHelpSearch,
        OpenManual,
        OpenShortcuts,
        PrintShortcuts,
        SaveLogFile,
        PlayStop,
        StopAndReturn,
    ]
);

/// Runs the registry's document command `id` (one of
/// [`DOCUMENT_COMMANDS`]) on the window's document, as its menu item or
/// key does.
#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct RunCommand {
    pub id: SharedString,
}

impl RunCommand {
    pub fn new(id: impl Into<SharedString>) -> Self {
        RunCommand { id: id.into() }
    }
}

/// A key of step entry (`step.*`, T among them) or of the Step Editor:
/// runs as [`RunCommand`], but a held key runs it again only for rest, tie
/// and Delete Last Step, and for what moves in the Step Editor
/// (the document window tells a repeat by the key not having come up).
///
/// The Step menu's items dispatch it too, with `from_menu` set: a menu
/// item is never a held key. Equality ignores `from_menu`, so macOS finds
/// the item's key among the step key bindings and shows it, with no
/// second binding of its own ([`step_bindings`] stay the only ones).
#[derive(Clone, Debug, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct StepKey {
    pub id: SharedString,
    pub from_menu: bool,
}

impl StepKey {
    /// The key's action, as [`step_bindings`] binds it.
    pub fn key(id: impl Into<SharedString>) -> Self {
        StepKey {
            id: id.into(),
            from_menu: false,
        }
    }

    /// The Step menu item's action.
    pub fn menu(id: impl Into<SharedString>) -> Self {
        StepKey {
            id: id.into(),
            from_menu: true,
        }
    }
}

impl PartialEq for StepKey {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for StepKey {}

/// A Region menu item or a key bound to a Region command (slice 10g
/// Task 5). The menu item asks for what it needs (Normalize…'s level, an
/// editor for Open in External Editor); a key never does: it runs as
/// Swift's `KeyDispatch` (`region_commands::perform_from_key`, Ruling 9).
/// Equality ignores `from_menu`, so macOS finds the item's key among the
/// key bindings and shows it, as [`StepKey`].
#[derive(Clone, Debug, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct RegionCommand {
    pub id: SharedString,
    pub from_menu: bool,
}

impl RegionCommand {
    /// The key's action, as [`bindings`] binds it.
    pub fn key(id: impl Into<SharedString>) -> Self {
        RegionCommand {
            id: id.into(),
            from_menu: false,
        }
    }

    /// The Region menu item's action.
    pub fn menu(id: impl Into<SharedString>) -> Self {
        RegionCommand {
            id: id.into(),
            from_menu: true,
        }
    }
}

impl PartialEq for RegionCommand {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for RegionCommand {}

/// A File menu item on the window's document (Swift `AppCommands`):
/// Import Audio…, Import MIDI File…, Open Co-Producer Copy…, Project
/// Settings…, Bounce…, the Export items, the report and Relink Media….
/// The document window handles it ([`crate::file_menu`]).
#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct FileCommand {
    pub id: SharedString,
}

/// A File menu item that needs no document: Create Demo Project with
/// Audio and Import Project's DAWproject… and AAF… (the app handles it,
/// [`crate::file_menu`]).
#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct AppFileCommand {
    pub id: SharedString,
}

/// Modify › Templates › ‹name›: runs saved template `name` on the
/// window's document (`modify.template` with its name). The document
/// window and its Select and Modify panel handle it.
#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct RunModifyTemplate {
    pub name: SharedString,
}

/// A macOS menu item that cannot run now. It has no handler anywhere, so
/// AppKit's validation (an action's availability) shows it disabled; a
/// `RunCommand` item would show enabled whatever its command's state.
#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct UnavailableCommand {
    pub id: SharedString,
}

/// A selection operation on the mixer's selected strips: a pick of the
/// channel name menu's group and VCA items or of the VCA picker. It runs
/// `op.command()` through the one implementation
/// ([`vizdaw_app::mixer::selection::run_op`]) that the keys and the
/// mixer bar's Add VCA run too.
#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = vizdaw, no_json)]
pub struct MixerMenuItem {
    pub op: MixerOp,
}

pub use vizdaw_app::mixer::selection::MixerOp;

/// The key context of a document window's root.
pub const WINDOW_CONTEXT: &str = "DocumentWindow";
/// The key context of a plug-in or Built-in Synth window's root.
pub const PLUGIN_WINDOW_CONTEXT: &str = "PluginWindow";
/// The Settings window's key context: no document key acts in it.
pub const SETTINGS_WINDOW_CONTEXT: &str = "SettingsWindow";
/// The Plugin Manager window's key context: no document key acts in it.
pub const PLUGIN_MANAGER_CONTEXT: &str = "PluginManagerWindow";
/// A Select and Modify panel's key context: Return is Apply, and its
/// document's chords (keys with ⌘ or ⌃) act on that document, as its menu
/// commands do; its bare keys do not (a field types them).
pub const MODIFY_PANEL_CONTEXT: &str = "ModifyPanel";
/// A Media Pool window's key context: the Select and Modify panel's (so
/// its document's chords, keys with ⌘ or ⌃, act on that document, as its
/// menu commands do, and its bare keys do not) and its own name.
pub const MEDIA_POOL_CONTEXT: &str = "ModifyPanel MediaPool";
/// The editor commands (`commands::EDITOR_COMMANDS`) the GPUI app routes
/// to its menus, keys and control channel: the grid, the Piano Roll, the
/// List, the Strip Chart, the Drum Grid, closing the detail, Insert Event
/// (the List's), the nudges and the torn-off windows (Open … in Window).
pub const ROUTED_EDITOR_COMMANDS: &[&str] = &[
    "editors.snap",
    "editors.tool_arrow",
    "editors.tool_pencil",
    "editors.tool_eraser",
    "editors.tool_split",
    "editors.piano_roll",
    "editors.list",
    "editors.strip_chart",
    "editors.drum_grid",
    "editors.step_editor",
    "editors.piano_roll_window",
    "editors.list_window",
    "editors.strip_chart_window",
    "editors.drum_grid_window",
    "editors.step_editor_window",
    "editors.close_detail",
    "editors.insert_event",
    "editors.nudge_earlier",
    "editors.nudge_later",
    "editors.nudge_up",
    "editors.nudge_down",
];

/// Whether the menus, keys and control channel route `id` to
/// `commands::run`: the document, editor, Drum, view, mixer, Modify and
/// Region commands (`commands::DRUM_COMMANDS`, `commands::VIEW_COMMANDS`,
/// `commands::MIXER_COMMANDS`, `commands::MODIFY_COMMANDS`,
/// `commands::REGION_COMMANDS` and the channel's Set Fade Shape), and the
/// take and track routing commands (`commands::TAKE_COMMANDS`,
/// `commands::ROUTING_COMMANDS`; slice 10h).
pub fn routed(id: &str) -> bool {
    DOCUMENT_COMMANDS.contains(&id)
        || TAKE_COMMANDS.contains(&id)
        || ROUTING_COMMANDS.contains(&id)
        || ROUTED_EDITOR_COMMANDS.contains(&id)
        || DRUM_COMMANDS.contains(&id)
        || VIEW_COMMANDS.contains(&id)
        || MIXER_COMMANDS.contains(&id)
        || MODIFY_COMMANDS.contains(&id)
        || SEQUENCE_COMMANDS.contains(&id)
        || DESTINATION_COMMANDS.contains(&id)
        || MEDIA_POOL_COMMANDS.contains(&id)
        || vizdaw_app::view::SHOW_COMMANDS.contains(&id)
        || is_region(id)
        || vizdaw_app::looper::is_command(id)
        || vizdaw_app::step_editor::is_command(id)
}

/// A Region menu command, or the channel's key-only Set Fade Shape.
pub fn is_region(id: &str) -> bool {
    REGION_COMMANDS.contains(&id) || id == SET_FADE_SHAPE
}

/// Where unmodified keys act: in a document window, but never while a text
/// field has focus (typing a space must not start the transport).
pub const UNMODIFIED_KEYS: &str = "DocumentWindow && !TextInput";

/// The document window's key context identifier while step entry is on.
pub const STEP_CONTEXT: &str = "StepEntry";
/// The identifier while "reserve number row" keeps the row the locators'.
pub const RESERVE_CONTEXT: &str = "ReserveNumberRow";
/// The identifier while the Arrange window has the keyboard.
pub const ARRANGE_CONTEXT: &str = "ArrangeKeys";
/// Where the keys that step the selected track act: the editors, the
/// sliders and the text fields keep their arrows.
pub const ARRANGE_KEYS: &str = "DocumentWindow && ArrangeKeys && !TextInput";
/// The identifier while the Step Editor has the keyboard.
pub const STEP_EDITOR_CONTEXT: &str = "StepEditorKeys";
/// Where the Step Editor's own keys act. Bound after the global keys and
/// before step entry's, they win over the first and give way to the second.
pub const STEP_EDITOR_KEYS: &str = "DocumentWindow && StepEditorKeys && !TextInput";
/// Where its keys on the number row act: unless the row is reserved for the
/// locators.
pub const STEP_EDITOR_NUMBER_KEYS: &str =
    "DocumentWindow && StepEditorKeys && !ReserveNumberRow && !TextInput";
/// Where step entry's keys act: in a document window with step entry on,
/// never while a text field has focus. Bound after the global keys, they
/// win the same keystroke (GPUI takes the later of two equally deep
/// bindings).
pub const STEP_KEYS: &str = "DocumentWindow && StepEntry && !TextInput";
/// Where step entry's number row acts: as [`STEP_KEYS`], unless the row
/// is reserved for the locators.
pub const STEP_NUMBER_KEYS: &str = "DocumentWindow && StepEntry && !ReserveNumberRow && !TextInput";

/// The identifier while the keyboard layout is a US one: only there is
/// ⌥⇧`digit` delivered as the US shifted character ([`delivered`]).
pub const US_LAYOUT_CONTEXT: &str = "UsLayout";

/// Whether keyboard layout `id` (GPUI's `keyboard_layout().id()`) is a US
/// layout, whose shifted digits are `!@#$%^&*()`: macOS's U.S., ABC and
/// U.S. Extended input sources, Linux's "English (US)". Conservative:
/// any other id, international US variants among them, is not.
pub fn us_layout(id: &str) -> bool {
    matches!(
        id,
        "com.apple.keylayout.US"
            | "com.apple.keylayout.ABC"
            | "com.apple.keylayout.USExtended"
            | "English (US)"
    )
}

/// The key context of the document window's root: step entry on, the Step
/// Editor with the keys, the number row reserved, a US layout, the Arrange
/// window with the keys.
pub fn window_context(place: KeyPlace, reserve_numbers: bool, us: bool, arrange: bool) -> String {
    let mut c = WINDOW_CONTEXT.to_owned();
    if us {
        c.push(' ');
        c.push_str(US_LAYOUT_CONTEXT);
    }
    if arrange {
        c.push(' ');
        c.push_str(ARRANGE_CONTEXT);
    }
    if place.step_editor {
        c.push(' ');
        c.push_str(STEP_EDITOR_CONTEXT);
    }
    if place.step_entry {
        c.push(' ');
        c.push_str(STEP_CONTEXT);
    }
    if reserve_numbers {
        c.push(' ');
        c.push_str(RESERVE_CONTEXT);
    }
    c
}

/// The views that take Delete while they have the keyboard: during step
/// entry Delete is Delete Last Step over them too (Swift's key monitor
/// runs before the views).
const STEP_OVER: &[&str] = &[
    crate::piano_roll::CONTEXT,
    crate::list_editor::CONTEXT,
    crate::arrangement::CONTEXT,
];

/// ⇧`digit` as macOS and Linux report it on a US layout: the shifted
/// character with ⇧ folded in (⌥⇧2 arrives as `alt-@`). Bound only where
/// [`US_LAYOUT_CONTEXT`] holds: on another layout the character is another
/// key's (German ⌥⇧6 is `alt-&`), so there ⌥⇧`digit` has no key.
fn us_shifted_digit(key: &str) -> Option<&'static str> {
    Some(match key {
        "1" => "!",
        "2" => "@",
        "3" => "#",
        "4" => "$",
        "5" => "%",
        "6" => "^",
        "7" => "&",
        "8" => "*",
        "9" => "(",
        "0" => ")",
        _ => return None,
    })
}

/// `keystroke` (`alt-shift-2`) as the platforms deliver it, when that
/// differs: ⇧ and a digit become the US shifted character.
fn delivered(keystroke: &str, chord: &Chord) -> Option<String> {
    if chord.mods & SHIFT == 0 || chord.mods & (COMMAND | CONTROL) != 0 {
        return None;
    }
    let (head, key) = keystroke.rsplit_once('-')?;
    let shifted = us_shifted_digit(key)?;
    let head = head.replace("shift", "");
    let head: Vec<&str> = head.split('-').filter(|p| !p.is_empty()).collect();
    let mut out = head.join("-");
    if !out.is_empty() {
        out.push('-');
    }
    out.push_str(shifted);
    Some(out)
}

/// The menus, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuModel {
    pub menus: Vec<MenuSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSpec {
    pub title: String,
    pub items: Vec<ItemSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemSpec {
    /// A command: a registry ID for document commands, else one of the
    /// slice 1 items' IDs below. `keys` is the first chord as menus show
    /// it. `checked` is a toggle's state (`None`: not a toggle).
    Command {
        id: &'static str,
        title: String,
        keys: Option<String>,
        enabled: bool,
        checked: Option<bool>,
    },
    /// A submenu: its title, whether it opens, its items.
    Submenu {
        title: String,
        enabled: bool,
        items: Vec<ItemSpec>,
    },
    /// Modify › Templates › `name` ([`RunModifyTemplate`]).
    Template {
        name: String,
        enabled: bool,
    },
    /// A heading that does nothing ("Selected Strips").
    Heading(String),
    Separator,
}

/// Where a command's item is in a [`MenuModel`] (Show ›, Help slice
/// Task 9): the menu's index, the item's row at each depth (a submenu's
/// row, then its item's), and the titles along the way, the menu's first
/// (`["Window", "Mixer"]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemPath {
    pub menu: usize,
    pub rows: Vec<usize>,
    pub titles: Vec<String>,
}

impl ItemPath {
    /// The path as the menu copy heads it: "Window ▸ Mixer".
    pub fn text(&self) -> String {
        self.titles.join(" \u{25b8} ")
    }
}

/// The first item of `model` that runs `id`, submenus searched where they
/// stand; `None` when no menu has it (a key-only command).
pub fn find_item(model: &MenuModel, id: &str) -> Option<ItemPath> {
    fn walk(items: &[ItemSpec], id: &str, rows: &mut Vec<usize>, titles: &mut Vec<String>) -> bool {
        for (row, item) in items.iter().enumerate() {
            match item {
                ItemSpec::Command { id: it, title, .. } if *it == id => {
                    rows.push(row);
                    titles.push(title.clone());
                    return true;
                }
                ItemSpec::Submenu { title, items, .. } => {
                    rows.push(row);
                    titles.push(title.clone());
                    if walk(items, id, rows, titles) {
                        return true;
                    }
                    rows.pop();
                    titles.pop();
                }
                _ => {}
            }
        }
        false
    }
    model.menus.iter().enumerate().find_map(|(menu, spec)| {
        let (mut rows, mut titles) = (vec![], vec![spec.title.clone()]);
        walk(&spec.items, id, &mut rows, &mut titles).then_some(ItemPath { menu, rows, titles })
    })
}

// Slice 1's items. Where the registry has the command its ID is used (for
// the keys shown).
const APP_QUIT: &str = "app.quit";
/// VizDAW › Settings… (menu-local: Swift's was the app menu's built-in
/// item, never a registry command).
const APP_SETTINGS: &str = "app.settings";
/// VizDAW › About VizDAW (menu-local; [`OpenAbout`]).
const APP_ABOUT: &str = "app.about";
/// VizDAW › Licences… (menu-local: Swift's was a command of the app
/// menu, never a registry command).
const APP_LICENCES: &str = "app.licences";
/// Window › Plugin Manager: app-wide, it needs no document
/// ([`OpenPluginManager`]).
const WINDOW_PLUGIN_MANAGER: &str = "window.plugin_manager";
/// Help › Search\u{2026}, VizDAW Manual and Keyboard Shortcuts: app-wide,
/// they need no document.
const HELP_SEARCH: &str = "help.search";
const HELP_MANUAL: &str = "help.manual";
const HELP_SHORTCUTS: &str = "help.shortcuts";
const HELP_PRINT_SHORTCUTS: &str = "help.print_shortcuts";
const HELP_SAVE_LOG: &str = "help.save_log";
const FILE_NEW: &str = "file.new";
const FILE_CREATE_DEMO: &str = "file.create_demo";
const FILE_OPEN: &str = "file.open";
const FILE_CLOSE: &str = "file.close";
const FILE_SAVE: &str = "file.save";
const FILE_SAVE_AS: &str = "file.save_as";
const EDIT_CUT: &str = "edit.cut";
const EDIT_COPY: &str = "edit.copy";
const EDIT_PASTE: &str = "edit.paste";
const EDIT_SELECT_ALL: &str = "edit.select_all";
const PLAY_STOP: &str = "transport.play_stop";
const STOP_AND_RETURN: &str = "transport.stop";

/// The File menu items the app handles with no document ([`AppFileCommand`]).
pub const APP_FILE_COMMANDS: &[&str] = &[
    "file.create_demo_audio",
    "file.import_dawproject",
    "file.import_aaf",
    "file.import_stems",
];

/// The File menu items that show their keys (Swift gives these a
/// `keyboardShortcut`; the others show none whatever the keymap says).
const FILE_KEYED: &[&str] = &[
    "file.new",
    "file.open",
    "file.open_copy",
    "media.import",
    "file.close",
    "file.save",
    "file.save_as",
    "media.relink",
];

/// The File menu items bound from the keymap ([`FileCommand`]); New,
/// Open, Close, Save and Save As keep slice 1's bindings.
const FILE_BOUND: &[&str] = &["file.open_copy", "media.import", "media.relink"];

/// The action a menu item's `id` dispatches: the slice 1 action for a
/// slice 1 item, [`AppFileCommand`] or [`FileCommand`] for the other
/// File items, [`StepKey`] for the Step items, [`RegionCommand`] for the
/// Region items, else [`RunCommand`].
pub fn action_for(id: &str) -> Box<dyn Action> {
    match id {
        APP_QUIT => Box::new(Quit),
        APP_SETTINGS => Box::new(OpenSettings),
        APP_ABOUT => Box::new(OpenAbout),
        APP_LICENCES => Box::new(crate::licences_window::OpenLicences),
        WINDOW_PLUGIN_MANAGER => Box::new(OpenPluginManager),
        HELP_SEARCH => Box::new(OpenHelpSearch),
        HELP_MANUAL => Box::new(OpenManual),
        HELP_SHORTCUTS => Box::new(OpenShortcuts),
        HELP_PRINT_SHORTCUTS => Box::new(PrintShortcuts),
        HELP_SAVE_LOG => Box::new(SaveLogFile),
        FILE_NEW => Box::new(NewDocument),
        FILE_CREATE_DEMO => Box::new(NewDemo),
        FILE_OPEN => Box::new(OpenDocument),
        FILE_CLOSE => Box::new(CloseWindow),
        FILE_SAVE => Box::new(Save),
        FILE_SAVE_AS => Box::new(SaveAs),
        EDIT_CUT => Box::new(text_input::Cut),
        EDIT_COPY => Box::new(text_input::Copy),
        EDIT_PASTE => Box::new(text_input::Paste),
        EDIT_SELECT_ALL => Box::new(text_input::SelectAll),
        PLAY_STOP => Box::new(PlayStop),
        STOP_AND_RETURN => Box::new(StopAndReturn),
        id if APP_FILE_COMMANDS.contains(&id) => Box::new(AppFileCommand {
            id: SharedString::new(id),
        }),
        id if commands::FILE_COMMANDS.contains(&id) => Box::new(FileCommand {
            id: SharedString::new(id),
        }),
        id if vizdaw_app::step_entry::STEP_COMMANDS.contains(&id) => {
            Box::new(StepKey::menu(SharedString::new(id)))
        }
        id if REGION_COMMANDS.contains(&id) => Box::new(RegionCommand::menu(SharedString::new(id))),
        id => Box::new(RunCommand::new(SharedString::new(id))),
    }
}

/// The first key of `id` in `keymap`, as menus show it on this platform.
fn keys_of(id: &str, keymap: &Keymap) -> Option<String> {
    key_text(id, keymap, cfg!(target_os = "macos"))
}

/// The first key of `id` that works on the platform (`mac`: macOS), as
/// menus show it: off macOS a ⌃ chord a ⌘ chord owns ([`owner`]) does
/// nothing, so it is not shown.
pub fn key_text(id: &str, keymap: &Keymap, mac: bool) -> Option<String> {
    keymap
        .chords(id)
        .into_iter()
        .find(|c| owner(c, keymap, mac).is_none())
        .map(|c| c.text())
}

/// Whether `id` is an Edit command a text field takes first.
pub(crate) fn text_key(id: &str) -> bool {
    matches!(id, EDIT_CUT | EDIT_COPY | EDIT_PASTE | EDIT_SELECT_ALL)
}

/// The commands whose chords the window binds ([`bindings`]): the
/// document, editor, view, mixer, Modify, Sequence and Region commands,
/// and the transport commands but the held keys and the slice 1 ones.
fn bound_ids() -> Vec<&'static str> {
    let transport = TRANSPORT_COMMANDS.iter().filter(|id| {
        !matches!(
            **id,
            "transport.play_stop"
                | "transport.stop"
                | "transport.rewind"
                | "transport.fast_forward"
        )
    });
    DOCUMENT_COMMANDS
        .iter()
        .filter(|id| {
            // Bound with the text fields' own actions.
            !text_key(id)
        })
        .chain(ROUTED_EDITOR_COMMANDS)
        .chain(&DRUM_COMMANDS)
        .chain(VIEW_COMMANDS)
        .chain(MIXER_COMMANDS)
        .chain(MODIFY_COMMANDS)
        .chain(SEQUENCE_COMMANDS.iter())
        .chain(REGION_COMMANDS)
        .chain(["automation.suspend", SHOW_PRESETS_FOLDER].iter())
        .chain(core_control::looper::IDS)
        .chain(core_control::pattern::IDS)
        .chain(transport)
        .copied()
        .collect()
}

/// `mods` as the keyboard has them off macOS, where ⌘ and ⌃ are both
/// Ctrl.
fn ctrl_folded(mods: u8) -> u8 {
    if mods & (COMMAND | CONTROL) == 0 {
        mods
    } else {
        (mods & !CONTROL) | COMMAND
    }
}

/// The ⌘ chord that owns `chord`'s keystroke on the platform (`mac`:
/// macOS), if any: off macOS, where ⌘ and ⌃ are both Ctrl, a ⌃ or ⌃⌘
/// chord (⌃1 Arrange View, ⌃⌘S Select by Rule) whose keystroke a ⌘ chord
/// without ⌃ has (⌘1 Piano Roll, ⌘S Save) is that ⌘ chord's: a bound
/// command's, a slice 1 item's or a text field's (⌘V Paste). `None` on
/// macOS, for a chord without ⌃, and for one no ⌘ chord shares. The key
/// bindings, the menus' keys and the channel's `ui.key` all follow it.
pub fn owner(chord: &Chord, keymap: &Keymap, mac: bool) -> Option<Chord> {
    if mac || chord.mods & CONTROL == 0 {
        return None;
    }
    let folded = ctrl_folded(chord.mods);
    let fixed = [FILE_NEW, FILE_OPEN, FILE_SAVE, FILE_SAVE_AS, FILE_CLOSE]
        .into_iter()
        .chain(FILE_BOUND.iter().copied())
        .chain(std::iter::once(WINDOW_PLUGIN_MANAGER))
        .flat_map(|id| keymap.chords(id));
    // The app menu's and the text fields' own `secondary-` keys.
    let own = ["q", ",", "x", "c", "v", "a"]
        .into_iter()
        .filter_map(|k| Chord::of_slot(k, COMMAND));
    bound_ids()
        .iter()
        .flat_map(|id| keymap.chords(id))
        .chain(fixed)
        .chain(own)
        .find(|c| {
            c.mods & COMMAND != 0
                && c.mods & CONTROL == 0
                && c.code == chord.code
                && ctrl_folded(c.mods) == folded
        })
}

/// File menu item `id`: the registry's title, its keys where Swift shows
/// them, enabled as Swift enables it on `front`.
fn file_item(id: &'static str, front: Option<&DocumentModel>, keymap: &Keymap) -> ItemSpec {
    ItemSpec::Command {
        id,
        title: registry::find(id).map_or(id, |c| c.title).to_owned(),
        keys: FILE_KEYED
            .contains(&id)
            .then(|| keys_of(id, keymap))
            .flatten(),
        enabled: commands::file_enabled(id, front),
        checked: None,
    }
}

/// The File menu (Swift `AppCommands`): the new-item group, then Close,
/// Save and Save As, then the project's own items. Import Project and
/// Import Stems Folder… open with no document; Export only with one.
fn file_items(front: Option<&DocumentModel>, keymap: &Keymap) -> Vec<ItemSpec> {
    let item = |id| file_item(id, front, keymap);
    vec![
        item("file.new"),
        item("file.open"),
        item("file.open_copy"),
        item("media.import"),
        item("file.import_midi"),
        ItemSpec::Submenu {
            title: "Import Project".into(),
            enabled: true,
            items: vec![item("file.import_dawproject"), item("file.import_aaf")],
        },
        item("file.import_stems"),
        item("file.create_demo"),
        item("file.create_demo_audio"),
        ItemSpec::Separator,
        item("file.close"),
        item("file.save"),
        item("file.save_as"),
        ItemSpec::Separator,
        item("file.project_settings"),
        item("file.bounce"),
        // The most complete export comes first (Swift, plan 6d).
        ItemSpec::Submenu {
            title: "Export".into(),
            enabled: front.is_some(),
            items: vec![
                item("file.export_dawproject"),
                item("file.export_aaf"),
                item("file.export_midi"),
                item("file.export_midi_clip"),
                item("file.export_for_daw"),
            ],
        },
        item("file.interchange_report"),
        item("media.relink"),
    ]
}

/// A slice 1 item: its slice 1 title, the registry's keys where it has the
/// command, else ⌘`key` (as slice 1 binds it); always enabled (whether its
/// action has a handler decides).
fn slice1(id: &'static str, title: &str, key: Option<&str>, keymap: &Keymap) -> ItemSpec {
    let keys = if registry::find(id).is_some() {
        keys_of(id, keymap)
    } else {
        key.and_then(|k| Chord::of_slot(k, COMMAND))
            .map(|c| c.text())
    };
    ItemSpec::Command {
        id,
        title: title.to_owned(),
        keys,
        enabled: true,
        checked: None,
    }
}

/// A Help item: the registry's title and the user's keys, always enabled.
fn help_item(id: &'static str, keymap: &Keymap) -> ItemSpec {
    let title = registry::find(id).map_or(id, |c| c.title);
    slice1(id, title, None, keymap)
}

/// A document command: the registry's title (Undo and Redo: the
/// document's label) and keys, enabled when it can run on `front`.
fn command(id: &'static str, front: Option<&DocumentModel>, keymap: &Keymap) -> ItemSpec {
    let title = match (id, front) {
        ("edit.undo", Some(d)) => d.undo_title(),
        ("edit.redo", Some(d)) => d.redo_title(),
        ("modify.again", Some(d)) => vizdaw_app::select_modify::modify_again_title(d.last_modify()),
        ("track.lock", Some(d)) => vizdaw_app::track_flags::lock_title(d).to_owned(),
        _ => registry::find(id).map_or(id, |c| c.title).to_owned(),
    };
    let checked = matches!(
        id,
        "automation.suspend"
            | "editors.snap"
            | "editors.tool_arrow"
            | "editors.tool_pencil"
            | "editors.tool_eraser"
            | "editors.tool_split"
            | "ui.view_arrange"
            | "ui.view_mix"
            | "ui.toggle_left"
            | "ui.toggle_bottom"
            | "ui.toggle_right"
            | "transport.overdub"
            | "transport.punch"
            | "transport.click"
            | "step.entry"
            | "step.whole"
            | "step.half"
            | "step.quarter"
            | "step.eighth"
            | "step.sixteenth"
            | "step.thirty_second"
            | "step.dot"
            | "step.triplet"
            | "modify.exact_mode"
            | "drum.show_velocity"
            | "drum.timeline"
            | "pattern.show_repeats"
            | "pattern.mute_row"
    )
    .then(|| front.is_some_and(|d| commands::is_on(id, d)));
    ItemSpec::Command {
        id,
        title,
        keys: keys_of(id, keymap),
        enabled: front.is_some_and(|d| commands::enabled(id, d)),
        checked,
    }
}

/// Close Detail Editor: enabled as Swift enabled it (a detail open), and
/// with an editor window in front, whose window it closes.
fn close_detail(front: Option<&DocumentModel>, keymap: &Keymap, torn_front: bool) -> ItemSpec {
    let mut item = command("editors.close_detail", front, keymap);
    if let ItemSpec::Command { enabled, .. } = &mut item {
        *enabled |= torn_front && front.is_some();
    }
    item
}

/// The Track menu. Hiding and locking are in it once the app offers them.
fn track_items(front: Option<&DocumentModel>, keymap: &Keymap) -> Vec<ItemSpec> {
    let cmd = |id| command(id, front, keymap);
    let mut items = vec![
        cmd("track.new_audio"),
        cmd("track.new_instrument"),
        cmd("track.new_midi"),
        ItemSpec::Separator,
        cmd("track.duplicate"),
        cmd("track.delete"),
        cmd("track.rename"),
        cmd("track.bounce_in_place"),
        ItemSpec::Separator,
    ];
    if core_control::track_flags::OFFERED {
        items.extend(core_control::track_flags::IDS.iter().map(|id| cmd(id)));
        items.push(ItemSpec::Separator);
    }
    items.extend([
        cmd("track.select_previous"),
        cmd("track.select_next"),
        ItemSpec::Separator,
        automation_menu(front, keymap),
        // `S/AppCommands.swift:273-274`.
        ItemSpec::Separator,
        cmd("track.make_mine"),
    ]);
    items
}

/// Track › Automation (owner, 2027-01-01: it was a menu of its own): the
/// selected strips' mode, then the app-wide switch.
fn automation_menu(front: Option<&DocumentModel>, keymap: &Keymap) -> ItemSpec {
    let cmd = |id| command(id, front, keymap);
    ItemSpec::Submenu {
        title: "Automation".into(),
        enabled: front.is_some(),
        items: vec![
            ItemSpec::Heading("Selected Strips".into()),
            cmd("automation.mode.off"),
            cmd("automation.mode.read"),
            cmd("automation.mode.touch"),
            cmd("automation.mode.latch"),
            cmd("automation.mode.write"),
            cmd("automation.mode.trim"),
            ItemSpec::Separator,
            cmd("automation.suspend"),
        ],
    }
}

/// The Audio menu (owner, 2026-12-21: it was Region): each of
/// `REGION_COMMANDS` in order, a separator before Open in External
/// Editor, then the Audio Editor.
fn audio_items(front: Option<&DocumentModel>, keymap: &Keymap) -> Vec<ItemSpec> {
    let mut items = Vec::new();
    for &id in REGION_COMMANDS {
        if id == vizdaw_app::region_commands::OPEN_EXTERNAL {
            items.push(ItemSpec::Separator);
        }
        items.push(command(id, front, keymap));
    }
    items.push(ItemSpec::Separator);
    items.push(command("editors.audio_editor", front, keymap));
    items
}

/// The MIDI menu (owner, 2026-12-21): the MIDI editors, then what the
/// Sequence, Drum and Step menus held, each in a submenu.
fn midi_items(front: Option<&DocumentModel>, keymap: &Keymap) -> Vec<ItemSpec> {
    let cmd = |id| command(id, front, keymap);
    let sub = |title: &str, items| ItemSpec::Submenu {
        title: title.to_owned(),
        enabled: front.is_some(),
        items,
    };
    // Until patterns are offered, a song without one shows nothing of them.
    let steps = |id| has_steps(front).then(|| cmd(id));
    let mut items = vec![
        cmd("editors.piano_roll"),
        cmd("editors.list"),
        cmd("editors.strip_chart"),
        cmd("editors.drum_grid"),
    ];
    items.extend(steps("editors.step_editor"));
    items.extend([
        ItemSpec::Separator,
        sub(
            "Sequence",
            vec![cmd("sequence.make_reference"), cmd("sequence.back")],
        ),
        sub(
            "Drum",
            vec![
                cmd("drum.add_row"),
                cmd("drum.show_velocity"),
                cmd("drum.split_row"),
                cmd("drum.remove_row"),
                ItemSpec::Separator,
                cmd("drum.timeline"),
            ],
        ),
    ]);
    if has_steps(front) {
        let pattern = PATTERN_MENU.iter().map(|id| match id {
            Some(id) => cmd(id),
            None => ItemSpec::Separator,
        });
        items.push(sub("Pattern", pattern.collect()));
    }
    items.extend([sub(
        "Step Entry",
        vec![
            cmd("step.entry"),
            ItemSpec::Separator,
            cmd("step.whole"),
            cmd("step.half"),
            cmd("step.quarter"),
            cmd("step.eighth"),
            cmd("step.sixteenth"),
            cmd("step.thirty_second"),
            ItemSpec::Separator,
            cmd("step.dot"),
            cmd("step.triplet"),
            cmd("step.tie"),
            cmd("step.rest"),
            cmd("step.delete_last"),
        ],
    )]);
    items
}

/// The Editors menu: the detail editors and the Audio Editor, then their
/// windows, then the rest; the Step Editor beside a pattern.
fn editors_items(
    front: Option<&DocumentModel>,
    keymap: &Keymap,
    torn_front: bool,
) -> Vec<ItemSpec> {
    let cmd = |id| command(id, front, keymap);
    let mut items = vec![
        cmd("editors.piano_roll"),
        cmd("editors.list"),
        cmd("editors.strip_chart"),
        cmd("editors.drum_grid"),
        cmd("editors.step_editor"),
        cmd("editors.audio_editor"),
        ItemSpec::Separator,
        cmd("editors.piano_roll_window"),
        cmd("editors.list_window"),
        cmd("editors.strip_chart_window"),
        cmd("editors.drum_grid_window"),
        cmd("editors.step_editor_window"),
        ItemSpec::Separator,
        close_detail(front, keymap, torn_front),
        cmd("editors.insert_event"),
        ItemSpec::Separator,
        cmd("editors.nudge_earlier"),
        cmd("editors.nudge_later"),
        cmd("editors.nudge_up"),
        cmd("editors.nudge_down"),
        ItemSpec::Separator,
        cmd("editors.snap"),
        ItemSpec::Separator,
        cmd("editors.tool_arrow"),
        cmd("editors.tool_pencil"),
        cmd("editors.tool_eraser"),
        cmd("editors.tool_split"),
    ];
    if !has_steps(front) {
        items.retain(|i| {
            !matches!(i, ItemSpec::Command { id, .. }
                if core_control::pattern::EDITOR_IDS.contains(id))
        });
    }
    items
}

/// Whether the menus have the Step Editor and its commands: beside a
/// pattern, or in every song once the app offers them.
fn has_steps(front: Option<&DocumentModel>) -> bool {
    let in_song = front.is_some_and(DocumentModel::has_pattern);
    !core_control::pattern::is_hidden("editors.step_editor", in_song)
}

/// MIDI > Pattern: the pattern, its rows, the selected row, its steps,
/// then where the Step Editor looks.
const PATTERN_MENU: &[Option<&str>] = &[
    Some("pattern.create"),
    Some("pattern.from_notes"),
    Some("pattern.to_notes"),
    None,
    Some("pattern.add_row"),
    Some("pattern.rename_row"),
    Some("pattern.change_note"),
    Some("pattern.hit_length"),
    Some("pattern.mute_row"),
    Some("pattern.row_up"),
    Some("pattern.row_down"),
    Some("pattern.remove_row"),
    None,
    Some("pattern.longer"),
    Some("pattern.shorter"),
    Some("pattern.next_size"),
    Some("pattern.fewer_hits"),
    Some("pattern.more_hits"),
    Some("pattern.spread"),
    Some("pattern.turn"),
    None,
    Some("pattern.toggle_step"),
    Some("pattern.velocity_up"),
    Some("pattern.velocity_down"),
    Some("pattern.repeats_up"),
    Some("pattern.repeats_down"),
    Some("pattern.show_repeats"),
    None,
    Some("pattern.swing_up"),
    Some("pattern.swing_down"),
    None,
    Some("pattern.next_step"),
    Some("pattern.previous_step"),
    Some("pattern.next_row"),
    Some("pattern.previous_row"),
    Some("pattern.next_bar"),
    Some("pattern.previous_bar"),
];

fn menu(title: &str, items: Vec<ItemSpec>) -> MenuSpec {
    MenuSpec {
        title: title.to_owned(),
        items,
    }
}

/// The menus for the front document (`None`: no document window), in the
/// Swift app's order. Menus not built yet are left out.
pub fn menu_model(front: Option<&DocumentModel>, keymap: &Keymap) -> MenuModel {
    menu_model_in(front, keymap, false)
}

/// [`menu_model`] with an editor window in front (`torn_front`): Close
/// Detail Editor is then enabled too, as it closes that window (owner
/// ruling 2026-12-01); Swift enabled it only with a detail open.
pub fn menu_model_in(
    front: Option<&DocumentModel>,
    keymap: &Keymap,
    torn_front: bool,
) -> MenuModel {
    // Quit's key and title as the registry keeps them for macOS.
    let (quit_key, quit_title) = bindings::RESERVED
        .iter()
        .find(|(k, m, _)| *k == "q" && *m == COMMAND)
        .map_or(("q", "Quit VizDAW"), |(k, _, t)| (*k, *t));
    let cmd = |id| command(id, front, keymap);
    MenuModel {
        menus: vec![
            menu(
                "VizDAW",
                vec![
                    slice1(APP_ABOUT, vizdaw_app::about::MENU_ITEM, None, keymap),
                    slice1(APP_LICENCES, vizdaw_app::licences::MENU_ITEM, None, keymap),
                    ItemSpec::Separator,
                    slice1(APP_SETTINGS, "Settings…", Some(","), keymap),
                    ItemSpec::Separator,
                    slice1(APP_QUIT, quit_title, Some(quit_key), keymap),
                ],
            ),
            menu("File", file_items(front, keymap)),
            menu(
                "Edit",
                vec![
                    cmd("edit.undo"),
                    cmd("edit.redo"),
                    ItemSpec::Separator,
                    slice1(EDIT_CUT, "Cut", Some("x"), keymap),
                    slice1(EDIT_COPY, "Copy", Some("c"), keymap),
                    slice1(EDIT_PASTE, "Paste", Some("v"), keymap),
                    cmd("edit.duplicate"),
                    cmd("edit.repeat"),
                    slice1(EDIT_SELECT_ALL, "Select All", Some("a"), keymap),
                    ItemSpec::Separator,
                    cmd("edit.split_at_playhead"),
                    cmd("edit.join"),
                    cmd("edit.mute_regions"),
                    cmd("edit.loop_regions"),
                    cmd("edit.rename_region"),
                ],
            ),
            menu(
                "View",
                vec![
                    cmd("ui.view_arrange"),
                    cmd("ui.view_mix"),
                    ItemSpec::Separator,
                    cmd("ui.toggle_left"),
                    cmd("ui.toggle_bottom"),
                    cmd("ui.toggle_right"),
                    ItemSpec::Separator,
                    // App-wide: the bar is a preference, so it is enabled
                    // with or without a document. Its sheet comes with the
                    // sheet; until then the item does nothing.
                    slice1(
                        "ui.customize_transport",
                        "Customize Transport Bar\u{2026}",
                        None,
                        keymap,
                    ),
                ],
            ),
            // The detail editors and the Audio Editor, then their windows
            // (`S/AppCommands.swift:191-213`), then the rest (`:455-467`).
            menu("Editors", editors_items(front, keymap, torn_front)),
            menu("Modify", modify_items(front, keymap)),
            menu("Track", track_items(front, keymap)),
            menu("Audio", audio_items(front, keymap)),
            menu("MIDI", midi_items(front, keymap)),
            menu("Transport", transport_items(front, keymap)),
            // The Media Pool and Song Notes follow the Plugin Manager
            // (`S/AppCommands.swift:166-172`); macOS adds the window list.
            // The Plugin Manager needs no document (`:161-162`).
            menu(
                "Window",
                vec![
                    cmd("window.mixer"),
                    slice1(WINDOW_PLUGIN_MANAGER, "Plugin Manager", None, keymap),
                    cmd("window.media_pool"),
                    cmd("window.song_notes"),
                ],
            ),
            // Last, as the platforms put it. The Help items run with no
            // document, and from the Manual window itself.
            menu(
                "Help",
                vec![
                    help_item(HELP_SEARCH, keymap),
                    help_item(HELP_MANUAL, keymap),
                    ItemSpec::Separator,
                    help_item(HELP_SHORTCUTS, keymap),
                    ItemSpec::Separator,
                    help_item(HELP_SAVE_LOG, keymap),
                ],
            ),
        ],
    }
}

/// The Modify menu (Swift `S/AppCommands.swift:228-254`): the five panel
/// tasks, Modify Again (titled by what it repeats), the saved templates
/// (off with none), Exact Mode with its check mark.
pub(crate) fn modify_items(front: Option<&DocumentModel>, keymap: &Keymap) -> Vec<ItemSpec> {
    let cmd = |id| command(id, front, keymap);
    let templates: Vec<ItemSpec> = front
        .map(|d| d.modify_templates())
        .unwrap_or_default()
        .iter()
        .map(|t| ItemSpec::Template {
            name: t.name.clone(),
            enabled: true,
        })
        .collect();
    vec![
        cmd("modify.select_by_rule"),
        cmd("modify.transpose"),
        cmd("modify.quantize"),
        cmd("modify.change"),
        cmd("modify.move"),
        ItemSpec::Separator,
        cmd("modify.again"),
        ItemSpec::Submenu {
            title: "Templates".into(),
            enabled: !templates.is_empty(),
            items: templates,
        },
        ItemSpec::Separator,
        thin_menu(front, keymap),
        ItemSpec::Separator,
        cmd("modify.exact_mode"),
    ]
}

/// Thin Automation's submenu, in the Modify menu: Low, Medium and High.
fn thin_menu(front: Option<&DocumentModel>, keymap: &Keymap) -> ItemSpec {
    let items = vizdaw_app::thin::THIN
        .iter()
        .map(|&(id, _, short)| {
            let mut item = command(id, front, keymap);
            if let ItemSpec::Command { title, .. } = &mut item {
                *title = short.to_owned();
            }
            item
        })
        .collect();
    ItemSpec::Submenu {
        title: vizdaw_app::thin::MENU.into(),
        enabled: front.is_some_and(vizdaw_app::thin::enabled),
        items,
    }
}

/// Runs selection operation `op` on `doc`'s mixer and its selected strips
/// ([`vizdaw_app::mixer::selection::run_op`]).
pub fn run_mixer_item(op: MixerOp, doc: &mut DocumentModel) {
    vizdaw_app::mixer::selection::run_op(op, doc);
}

/// The Transport menu: every transport command with a menu item, in
/// registry order, with Swift's dividers (after the markers, after Click,
/// after the field keys). Each item is enabled as its command says.
fn transport_items(front: Option<&DocumentModel>, keymap: &Keymap) -> Vec<ItemSpec> {
    let mut items = Vec::new();
    for c in registry::COMMANDS
        .iter()
        .filter(|c| c.id.starts_with("transport.") && c.menu_item)
    {
        items.push(command(c.id, front, keymap));
        if matches!(
            c.id,
            "transport.next_marker" | "transport.click" | "transport.go_punch"
        ) {
            items.push(ItemSpec::Separator);
        }
    }
    items
}

/// The GPUI key name of a registry key, if GPUI has one.
pub(crate) fn gpui_key(name: &str) -> Option<String> {
    let key = match name {
        "Return" | "Enter" => "enter",
        "Tab" => "tab",
        "Space" => "space",
        "Delete" => "backspace",
        "Escape" => "escape",
        "ForwardDelete" => "delete",
        "Home" => "home",
        "End" => "end",
        "PageUp" => "pageup",
        "PageDown" => "pagedown",
        "←" => "left",
        "→" => "right",
        "↓" => "down",
        "↑" => "up",
        "KeypadClear" | "Help" => return None,
        n if n.len() > 1 && n.starts_with('F') => return Some(n.to_ascii_lowercase()),
        // GPUI does not tell the keypad from the main keys.
        n => return Some(n.strip_prefix("Keypad").unwrap_or(n).to_ascii_lowercase()),
    };
    Some(key.to_owned())
}

/// A registry chord as a GPUI keystroke: ⌘ is `cmd-` on macOS and `ctrl-`
/// elsewhere (as `secondary!`), ⌃ `ctrl-`, ⌥ `alt-`, ⇧ `shift-`.
pub fn keystroke(chord: &Chord) -> Option<String> {
    let key = gpui_key(bindings::key_name(chord.code)?)?;
    let has = |bit| chord.mods & bit != 0;
    let mut s = String::new();
    if cfg!(target_os = "macos") {
        if has(CONTROL) {
            s.push_str("ctrl-");
        }
        if has(COMMAND) {
            s.push_str("cmd-");
        }
    } else if has(CONTROL) || has(COMMAND) {
        s.push_str("ctrl-");
    }
    if has(OPTION) {
        s.push_str("alt-");
    }
    if has(SHIFT) {
        s.push_str("shift-");
    }
    s.push_str(&key);
    Some(s)
}

/// `KeyBinding::new` wants a `&'static str` (`KeyBinding::load`, for
/// dynamic text, wants an `App`). Keystrokes come from a small, bounded
/// set (the registry's chords), so each is leaked once and reused.
pub(crate) fn interned(s: String) -> &'static str {
    static SEEN: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(&k) = seen.get(s.as_str()) {
        return k;
    }
    let k: &'static str = Box::leak(s.into_boxed_str());
    seen.insert(k);
    k
}

/// The context a chord of a fixed-key command binds in: `base` (`None`:
/// everywhere) for a chord with ⌘ or ⌃, and for a bare one (a bare key, ⇧
/// or ⌥) [`UNMODIFIED_KEYS`], which waits while a text field types. A
/// bare chord has no place in a window without those keys (`base` not the
/// document window's): `None`.
fn fixed_context(chord: &Chord, base: Option<&'static str>) -> Option<Option<&'static str>> {
    if chord.mods & (COMMAND | CONTROL) != 0 {
        Some(base)
    } else if base.is_none() || base == Some(WINDOW_CONTEXT) {
        Some(Some(UNMODIFIED_KEYS))
    } else {
        None
    }
}

/// One binding per chord of command `id` for a fixed-key action.
fn fixed_keys<A: Action>(
    keys: &mut Vec<KeyBinding>,
    keymap: &Keymap,
    id: &str,
    base: Option<&'static str>,
    action: impl Fn() -> A,
) {
    for chord in keymap.chords(id) {
        if bindings::key_name(chord.code).is_some_and(|n| n.starts_with("Keypad")) {
            continue;
        }
        let Some(k) = keystroke(&chord) else { continue };
        let Some(context) = fixed_context(&chord, base) else {
            continue;
        };
        if let Some(alias) = shifted_punctuation(&k, &chord) {
            keys.push(KeyBinding::new(interned(alias), action(), context));
        }
        keys.push(KeyBinding::new(interned(k), action(), context));
    }
}

/// `keystroke` (`cmd-shift-/`) as the platforms may deliver it with ⇧:
/// the shifted character, `cmd-?` (macOS reports shifted punctuation
/// that way when a command key is down).
fn shifted_punctuation(keystroke: &str, chord: &Chord) -> Option<String> {
    if chord.mods & SHIFT == 0 {
        return None;
    }
    let head = keystroke.strip_suffix("shift-/")?;
    Some(format!("{head}?"))
}

/// Slice 1's bindings (New, Open, Save, Save As, Close, Play/Stop and
/// Stop and Return from the keymap, so a rebind moves them; Quit and
/// Settings are the app menu's own), then one per chord of each document
/// and transport command (a chord without a modifier only where
/// [`UNMODIFIED_KEYS`] holds).
pub fn bindings(keymap: &Keymap) -> Vec<KeyBinding> {
    let mut keys = vec![
        KeyBinding::new(secondary!("q"), Quit, None),
        KeyBinding::new(secondary!(","), OpenSettings, None),
    ];
    fixed_keys(&mut keys, keymap, FILE_NEW, None, || NewDocument);
    fixed_keys(&mut keys, keymap, FILE_OPEN, None, || OpenDocument);
    fixed_keys(&mut keys, keymap, WINDOW_PLUGIN_MANAGER, None, || {
        OpenPluginManager
    });
    // Help: no context, so it reaches VizDAW from any window.
    fixed_keys(&mut keys, keymap, HELP_SEARCH, None, || OpenHelpSearch);
    fixed_keys(&mut keys, keymap, HELP_MANUAL, None, || OpenManual);
    fixed_keys(&mut keys, keymap, HELP_SHORTCUTS, None, || OpenShortcuts);
    fixed_keys(&mut keys, keymap, HELP_SAVE_LOG, None, || SaveLogFile);
    fixed_keys(&mut keys, keymap, HELP_PRINT_SHORTCUTS, None, || {
        PrintShortcuts
    });
    for ctx in [
        SETTINGS_WINDOW_CONTEXT,
        PLUGIN_MANAGER_CONTEXT,
        WINDOW_CONTEXT,
        PLUGIN_WINDOW_CONTEXT,
        MODIFY_PANEL_CONTEXT,
    ] {
        fixed_keys(&mut keys, keymap, FILE_CLOSE, Some(ctx), || CloseWindow);
    }
    // The panel's default button (a focused field's Return confirms it).
    keys.push(KeyBinding::new(
        "enter",
        crate::modify_panel::Apply,
        Some(MODIFY_PANEL_CONTEXT),
    ));
    // The document's keys, in its window and (keys with ⌘ or ⌃ only) in
    // its Select and Modify panel, which hands them to the window.
    for ctx in [WINDOW_CONTEXT, MODIFY_PANEL_CONTEXT] {
        fixed_keys(&mut keys, keymap, FILE_SAVE, Some(ctx), || Save);
        fixed_keys(&mut keys, keymap, FILE_SAVE_AS, Some(ctx), || SaveAs);
        fixed_keys(&mut keys, keymap, PLAY_STOP, Some(ctx), || PlayStop);
        fixed_keys(&mut keys, keymap, STOP_AND_RETURN, Some(ctx), || {
            StopAndReturn
        });
        // The File items Swift binds from the keymap (⇧⌘I Import Audio…).
        for &id in FILE_BOUND {
            for chord in keymap.chords(id) {
                if chord.mods & (COMMAND | CONTROL) == 0 {
                    continue;
                }
                let Some(k) = keystroke(&chord) else { continue };
                keys.push(KeyBinding::new(
                    interned(k),
                    FileCommand {
                        id: SharedString::new_static(id),
                    },
                    Some(ctx),
                ));
            }
        }
    }
    keys.extend(text_input::bindings());
    keys.extend(crate::manual_window::bindings());
    keys.extend(crate::list_editor::bindings());
    keys.extend(crate::piano_roll::bindings());
    keys.extend(crate::arrangement::bindings());
    // Select All in the window: a field's own binding is deeper and wins
    // while it has the keyboard; otherwise the focused view's events.
    // The same goes for Cut, Copy and Paste.
    let ctx = Some(WINDOW_CONTEXT);
    fixed_keys(&mut keys, keymap, EDIT_CUT, ctx, || text_input::Cut);
    fixed_keys(&mut keys, keymap, EDIT_COPY, ctx, || text_input::Copy);
    fixed_keys(&mut keys, keymap, EDIT_PASTE, ctx, || text_input::Paste);
    fixed_keys(&mut keys, keymap, EDIT_SELECT_ALL, ctx, || {
        text_input::SelectAll
    });
    // Rewind and Fast Forward are held keys: the window's key handler
    // steps them per key-down and lands on key-up. Their keypad twins
    // (Keypad- and Keypad+) are not bound: GPUI does not tell the keypad
    // from the main keys, and the main - and + are not theirs.
    let ids = bound_ids();
    for &id in ids.iter().filter(|id| !is_step_editor_key(id)) {
        for chord in keymap.chords(id) {
            if bindings::key_name(chord.code).is_some_and(|n| n.starts_with("Keypad")) {
                continue;
            }
            let Some(k) = keystroke(&chord) else { continue };
            // Off macOS a ⌃ chord a ⌘ chord owns is left to it.
            if owner(&chord, keymap, cfg!(target_os = "macos")).is_some() {
                continue;
            }
            // A chord without ⌘ or ⌃ (bare, ⇧ or ⌥) waits while a text
            // field has the keyboard, which types it (Swift's bare-key
            // rule, as the control channel's `bound_command`).
            let modified = chord.mods & (COMMAND | CONTROL) != 0;
            let context = if modified {
                WINDOW_CONTEXT
            } else if commands::TRACK_STEPS.contains(&id) {
                ARRANGE_KEYS
            } else {
                UNMODIFIED_KEYS
            };
            // A Region key runs as a key, never as its menu item.
            let bind = |k: &'static str, ctx: &str| {
                if REGION_COMMANDS.contains(&id) {
                    KeyBinding::new(k, RegionCommand::key(id), Some(ctx))
                } else {
                    KeyBinding::new(k, RunCommand::new(id), Some(ctx))
                }
            };
            if modified {
                keys.push(bind(interned(k.clone()), MODIFY_PANEL_CONTEXT));
            }
            // A looper is played beside its own panel, and the preset
            // commands act on the plug-in window in front.
            if vizdaw_app::looper::is_command(id)
                || vizdaw_app::presets::IDS.contains(&id)
                || id == SHOW_PRESETS_FOLDER
            {
                keys.push(bind(interned(k.clone()), PLUGIN_WINDOW_CONTEXT));
            }
            if let Some(alias) = delivered(&k, &chord) {
                let us = format!("{context} && {US_LAYOUT_CONTEXT}");
                keys.push(bind(interned(alias), &us));
            }
            keys.push(bind(interned(k), context));
        }
    }
    keys.extend(step_editor_bindings(keymap));
    keys.extend(step_bindings(keymap));
    keys
}

/// `id`'s keys are the Step Editor's own.
pub(crate) fn is_step_editor_key(id: &str) -> bool {
    registry::find(id).is_some_and(|c| c.context == registry::KeyContext::StepEditor)
}

/// The Step Editor's own keys, live only while it has the keyboard. As
/// [`StepKey`]s: a held one repeats only what moves, and no menu item takes
/// a bare arrow or Return as its key. Keypad twins are not bound, as for
/// step entry.
fn step_editor_bindings(keymap: &Keymap) -> Vec<KeyBinding> {
    let mut keys = Vec::new();
    let ids = core_control::pattern::IDS.iter();
    for &id in ids.filter(|id| is_step_editor_key(id)) {
        for chord in keymap.chords(id) {
            if bindings::key_name(chord.code).is_some_and(|n| n.starts_with("Keypad"))
                || owner(&chord, keymap, cfg!(target_os = "macos")).is_some()
            {
                continue;
            }
            let Some(k) = keystroke(&chord) else { continue };
            let context = if chord.number_row() {
                STEP_EDITOR_NUMBER_KEYS
            } else {
                STEP_EDITOR_KEYS
            };
            let bind = |k: String, context: &str| {
                let action = StepKey::key(SharedString::new_static(id));
                KeyBinding::new(interned(k), action, Some(context))
            };
            if let Some(alias) = delivered(&k, &chord) {
                keys.push(bind(alias, &format!("{context} && {US_LAYOUT_CONTEXT}")));
            }
            keys.push(bind(k, context));
        }
    }
    keys
}

/// Step entry's keys, after the global ones: T (Step Entry) wherever bare
/// keys act, the rest only while step entry is on ([`STEP_KEYS`]; the
/// number row [`STEP_NUMBER_KEYS`]), Delete also over the views that take
/// it. Keypad twins are not bound: GPUI does not tell the keypad from the
/// main keys.
fn step_bindings(keymap: &Keymap) -> Vec<KeyBinding> {
    let mut keys = Vec::new();
    for &id in vizdaw_app::step_entry::STEP_COMMANDS {
        let global = registry::find(id).is_some_and(|c| c.context == registry::KeyContext::Global);
        for chord in keymap.chords(id) {
            if bindings::key_name(chord.code).is_some_and(|n| n.starts_with("Keypad")) {
                continue;
            }
            let Some(k) = keystroke(&chord) else { continue };
            let step = || StepKey::key(SharedString::new_static(id));
            let bare = chord.mods & (COMMAND | CONTROL) == 0;
            let context = match (global, bare) {
                (true, true) => UNMODIFIED_KEYS.to_owned(),
                (true, false) => WINDOW_CONTEXT.to_owned(),
                (false, _) if chord.number_row() => STEP_NUMBER_KEYS.to_owned(),
                (false, _) => STEP_KEYS.to_owned(),
            };
            let k = interned(k);
            keys.push(KeyBinding::new(k, step(), Some(&context)));
            if !global && k == "backspace" {
                for over in STEP_OVER {
                    let context = format!("{STEP_CONTEXT} > {over} && !TextInput");
                    keys.push(KeyBinding::new(k, step(), Some(&context)));
                }
            }
        }
    }
    keys
}

/// `model` as GPUI menus. An item that cannot run gets an action with no
/// handler, so macOS shows it disabled (its key is then not shown).
pub fn menus(model: &MenuModel) -> Vec<Menu> {
    model
        .menus
        .iter()
        .map(|m| Menu::new(m.title.clone()).items(m.items.iter().map(menu_item)))
        .collect()
}

/// An unavailable item: an action with no handler, shown disabled.
fn unavailable_item(title: &str) -> MenuItem {
    MenuItem::action(
        title.to_owned(),
        UnavailableCommand {
            id: SharedString::new_static(""),
        },
    )
    .disabled(true)
}

fn menu_item(i: &ItemSpec) -> MenuItem {
    match i {
        ItemSpec::Separator => MenuItem::separator(),
        ItemSpec::Heading(title) => unavailable_item(title),
        ItemSpec::Submenu {
            title,
            enabled,
            items,
        } => MenuItem::submenu(
            Menu::new(title.clone())
                .items(items.iter().map(menu_item))
                .disabled(!enabled),
        ),
        ItemSpec::Template { name, enabled } if !enabled => unavailable_item(name),
        ItemSpec::Template { name, .. } => MenuItem::action(
            name.clone(),
            RunModifyTemplate {
                name: name.clone().into(),
            },
        ),
        ItemSpec::Command {
            id, title, enabled, ..
        } if !enabled => MenuItem::action(
            title.clone(),
            UnavailableCommand {
                id: SharedString::new_static(id),
            },
        )
        .disabled(true),
        ItemSpec::Command {
            id, title, checked, ..
        } => MenuItem::Action {
            name: title.clone().into(),
            action: action_for(id),
            os_action: None,
            checked: checked.unwrap_or(false),
            disabled: false,
        },
    }
}

/// The menu model the platform menus show now, and whether they show it
/// with every item off (a file panel is up).
struct ShownMenus {
    model: MenuModel,
    blocked: bool,
}

impl Global for ShownMenus {}

/// Shows `model` in the platform menus, unless they already show it.
/// While a file panel or the New Project format panel is up every item
/// is off (Swift's panels and its format alert were app-modal).
pub fn show(model: MenuModel, cx: &mut App) {
    let blocked = crate::file_panels::is_up(cx) || crate::file_menu::format_panel_up(cx);
    if cx
        .try_global::<ShownMenus>()
        .is_some_and(|s| s.model == model && s.blocked == blocked)
    {
        return;
    }
    let menus = if blocked {
        menus(&blocked_model(&model))
    } else {
        menus(&model)
    };
    cx.set_global(ShownMenus { model, blocked });
    cx.set_menus(menus);
}

/// Shows the current model again (a file panel came up or went away).
pub fn refresh(cx: &mut App) {
    if let Some(model) = cx.try_global::<ShownMenus>().map(|s| s.model.clone()) {
        show(model, cx);
    }
}

/// What the platform menus show now: the model as shown, with every item
/// off while a file panel is up.
pub fn shown(cx: &App) -> Option<MenuModel> {
    cx.try_global::<ShownMenus>().map(|s| {
        if s.blocked {
            blocked_model(&s.model)
        } else {
            s.model.clone()
        }
    })
}

/// `model` with every item off.
pub fn blocked_model(model: &MenuModel) -> MenuModel {
    fn off(i: &ItemSpec) -> ItemSpec {
        match i {
            ItemSpec::Command {
                id,
                title,
                keys,
                checked,
                ..
            } => ItemSpec::Command {
                id,
                title: title.clone(),
                keys: keys.clone(),
                enabled: false,
                checked: *checked,
            },
            ItemSpec::Template { name, .. } => ItemSpec::Template {
                name: name.clone(),
                enabled: false,
            },
            ItemSpec::Submenu { title, items, .. } => ItemSpec::Submenu {
                title: title.clone(),
                enabled: false,
                items: items.iter().map(off).collect(),
            },
            other => other.clone(),
        }
    }
    MenuModel {
        menus: model
            .menus
            .iter()
            .map(|m| MenuSpec {
                title: m.title.clone(),
                items: m.items.iter().map(off).collect(),
            })
            .collect(),
    }
}

/// Binds the app's keys again from its bindings and shows the front
/// document's menus with them (after a load, a reset or a change on the
/// Keys page). The windows' own menu bars follow on their next draw.
pub fn rebind(cx: &mut App) {
    let app = crate::AppState::global(cx);
    let (keymap, model) = {
        let s = app.read(cx);
        let keymap = s.keys.keymap().clone();
        let front = s.store.front().and_then(|d| s.store.document(d));
        let torn_front = s
            .store
            .key_window()
            .and_then(|(_, token)| s.windows().iter().find(|w| w.token == token))
            .is_some_and(|w| w.kind.torn().is_some());
        let model = menu_model_in(front, &keymap, torn_front);
        (keymap, model)
    };
    cx.clear_key_bindings();
    cx.bind_keys(bindings(&keymap));
    show(model, cx);
    cx.refresh_windows();
}

/// Binds the keys and sets the menus (no document yet).
pub fn install(keymap: &Keymap, cx: &mut App) {
    cx.bind_keys(bindings(keymap));
    show(menu_model(None, keymap), cx);
}
