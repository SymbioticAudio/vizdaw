//! The preset commands from their beginning to their end (own presets):
//! `mixer.load_preset`, `mixer.save_preset`, `mixer.rename_preset` and
//! `mixer.delete_preset`. A file may take seconds, so each has a beginning
//! here ([`begin`], or for a row of the plug-in window's menu [`load`],
//! [`save`], [`rename`] and [`delete`]), its [`PresetWork::run`] on the
//! background executor, and [`finish`] here again.
//!
//! [`crate::commands::run`] does all three at once: for Co-Producer, whose
//! plan is one stretch on the main thread, and for a factory preset, which
//! has no file.
//!
//! [`PresetMenu`] is the Preset menu of a plug-in window, all but drawn, and
//! [`PresetDialog`] what its dialogs ask.

use core_control::registry::{self, ArgValue};
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::presets::{PresetName, new_preset_name};
use vizdaw_ffi::{
    CurrentPreset, OwnPresetRow, PluginPresetsRow, PresetDone, PresetFrom, PresetWork, VizError,
};

use crate::commands::{Ran, check_names, from_viz, ran};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;

pub const LOAD: &str = "mixer.load_preset";
pub const SAVE: &str = "mixer.save_preset";
pub const RENAME: &str = "mixer.rename_preset";
pub const DELETE: &str = "mixer.delete_preset";

/// The preset commands.
pub const IDS: [&str; 4] = [LOAD, SAVE, RENAME, DELETE];

/// Begins command `id`, which finds the preset by its name.
pub fn begin(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &DocumentModel,
) -> Result<PresetWork, ControlError> {
    check_names(id, args)?;
    start(id, doc, || doc.session().preset_command(id, args))
}

/// [`LOAD`] for a row of the menu: `mark` tells two of one name apart.
pub fn load(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    from: PresetFrom,
    mark: Option<String>,
) -> Result<PresetWork, ControlError> {
    start(LOAD, doc, || {
        doc.session()
            .preset_load(slot, name.to_owned(), Some(from), mark)
    })
}

/// [`SAVE`]: `replace` is the mark of the preset the user said yes to
/// replacing.
pub fn save(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    replace: Option<String>,
) -> Result<PresetWork, ControlError> {
    start(SAVE, doc, || {
        doc.session().preset_save(slot, name.to_owned(), replace)
    })
}

/// [`RENAME`] for the row with `mark`.
pub fn rename(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    to: &str,
    mark: String,
) -> Result<PresetWork, ControlError> {
    start(RENAME, doc, || {
        doc.session()
            .preset_rename(slot, name.to_owned(), to.to_owned(), mark)
    })
}

/// [`DELETE`] for the row with `mark`.
pub fn delete(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    mark: String,
) -> Result<PresetWork, ControlError> {
    start(DELETE, doc, || {
        doc.session().preset_delete(slot, name.to_owned(), mark)
    })
}

fn start(
    id: &str,
    doc: &DocumentModel,
    work: impl FnOnce() -> Result<PresetWork, VizError>,
) -> Result<PresetWork, ControlError> {
    core_fsafe::app_log!("command {id}");
    if doc.gesture_open() {
        return Err(ControlError::new(ErrorCode::Unavailable, GESTURE_OPEN));
    }
    work().map_err(|e| logged(id, from_viz(&e)))
}

/// Takes what the work of command `id` came to into the song. The status
/// is the command's title, or what the core says about the edit. The error
/// is the sentence for the user.
pub fn finish(id: &str, done: PresetDone, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    finish_list(done, doc).map_err(|e| logged(id, from_viz(&e)))?;
    if doc.snapshot().edit_notes.is_empty() {
        doc.set_status(registry::find(id).map(|c| c.title.to_owned()));
    }
    Ok(ran(doc))
}

/// Begins listing the user's presets for slot `slot` again.
pub fn list(doc: &DocumentModel, slot: u64) -> Result<PresetWork, VizError> {
    doc.session().preset_list(slot)
}

/// Takes the list that [`list`]'s work read. The plug-in windows read their
/// presets again, also after an error: the list is up to date then too.
pub fn finish_list(done: PresetDone, doc: &mut DocumentModel) -> Result<(), VizError> {
    let result = doc.session().preset_finish(done);
    doc.presets_changed();
    doc.apply_result(result)
}

fn logged(id: &str, e: ControlError) -> ControlError {
    core_fsafe::app_log!("command {id}: {}", e.message);
    e
}

// The menu.

/// What the button and its menu are called; its text while it is grey.
pub const PRESET: &str = "Preset";
/// The button's text when the sound is no preset's.
pub const CUSTOM: &str = "Custom";
/// The alert of preset work that failed.
pub const PRESET_FAILED: &str = "Preset Failed";
const FACTORY: &str = "Factory";
const YOURS: &str = "Yours";
/// The core lists no more files than this.
const ONLY_THE_FIRST: &str = "Only the first 2,000 are shown";

/// The Preset button in a plug-in window's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetFace {
    /// The preset's name, [`CUSTOM`], or [`PRESET`] while it is grey.
    pub text: String,
    /// Why it is grey and opens no menu.
    pub off: Option<String>,
}

/// What a submenu does to one of the user's presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnAct {
    Rename,
    Delete,
}

impl OwnAct {
    pub fn title(self) -> &'static str {
        match self {
            OwnAct::Rename => "Rename",
            OwnAct::Delete => "Delete",
        }
    }

    /// The command it runs.
    pub fn command(self) -> &'static str {
        match self {
            OwnAct::Rename => RENAME,
            OwnAct::Delete => DELETE,
        }
    }
}

/// One line of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetLine {
    Heading(&'static str),
    /// A pick loads it.
    Preset {
        name: String,
        from: PresetFrom,
        /// Which file, for one of the user's.
        mark: Option<String>,
        ticked: bool,
        enabled: bool,
    },
    /// A grey line that says something about the list.
    Note(String),
    Separator,
    Save {
        enabled: bool,
    },
    /// A submenu of the user's presets.
    Own {
        act: OwnAct,
        enabled: bool,
        presets: Vec<OwnPresetRow>,
    },
    ShowFolder,
}

impl PresetLine {
    /// The words of the line; none for a separator.
    pub fn title(&self) -> &str {
        match self {
            PresetLine::Heading(t) => t,
            PresetLine::Preset { name, .. } => name,
            PresetLine::Note(t) => t,
            PresetLine::Separator => "",
            PresetLine::Save { .. } => "Save Preset\u{2026}",
            PresetLine::Own { act, .. } => act.title(),
            PresetLine::ShowFolder => "Show Presets Folder",
        }
    }
}

/// The Preset menu of a plug-in window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresetMenu {
    /// None: the header has no Preset button (the looper, a slot that is
    /// gone).
    pub face: Option<PresetFace>,
    pub lines: Vec<PresetLine>,
}

impl PresetMenu {
    pub fn of(row: &PluginPresetsRow) -> PresetMenu {
        if !row.offered {
            return PresetMenu::default();
        }
        let current = row.current.as_ref();
        let text = match (&row.off_reason, current) {
            (Some(_), _) => PRESET,
            (None, Some(c)) => &c.name,
            (None, None) => CUSTOM,
        };
        let face = PresetFace {
            text: text.to_owned(),
            off: row.off_reason.clone(),
        };
        let mut lines = Vec::new();
        if !row.factory.is_empty() {
            lines.push(PresetLine::Heading(FACTORY));
        }
        lines.extend(row.factory.iter().map(|name| PresetLine::Preset {
            name: name.clone(),
            from: PresetFrom::Factory,
            mark: None,
            ticked: is(current, PresetFrom::Factory, name),
            enabled: true,
        }));
        let notes = notes(row);
        if !row.yours.is_empty() || !notes.is_empty() {
            lines.push(PresetLine::Heading(YOURS));
        }
        // Two files may have the shown name, and which of them it is, is not
        // known here: then neither is ticked.
        let shown = |p: &OwnPresetRow| is(current, PresetFrom::Yours, &p.name);
        let one = row.yours.iter().filter(|p| shown(p)).count() == 1;
        lines.extend(row.yours.iter().map(|p| PresetLine::Preset {
            name: p.name.clone(),
            from: PresetFrom::Yours,
            mark: Some(p.mark.clone()),
            ticked: one && shown(p),
            enabled: true,
        }));
        lines.extend(notes.into_iter().map(PresetLine::Note));
        if !lines.is_empty() {
            lines.push(PresetLine::Separator);
        }
        lines.push(PresetLine::Save { enabled: true });
        for act in [OwnAct::Rename, OwnAct::Delete] {
            lines.push(PresetLine::Own {
                act,
                enabled: !row.yours.is_empty(),
                presets: row.yours.clone(),
            });
        }
        lines.push(PresetLine::ShowFolder);
        PresetMenu {
            face: Some(face),
            lines,
        }
    }

    /// Whether the button opens the menu.
    pub fn opens(&self) -> bool {
        self.face.as_ref().is_some_and(|f| f.off.is_none())
    }

    /// The menu while a preset is still loading into the slot: no other one
    /// can be loaded, and the sound to save is about to change.
    pub fn while_loading(mut self) -> PresetMenu {
        for line in &mut self.lines {
            if let PresetLine::Preset { enabled, .. } | PresetLine::Save { enabled } = line {
                *enabled = false;
            }
        }
        self
    }
}

fn is(current: Option<&CurrentPreset>, from: PresetFrom, name: &str) -> bool {
    current.is_some_and(|c| c.from == from && c.name == name)
}

/// What the list leaves out.
fn notes(row: &PluginPresetsRow) -> Vec<String> {
    let unreadable = match row.unreadable {
        0 => None,
        1 => Some("1 preset could not be read".to_owned()),
        n => Some(format!("{n} presets could not be read")),
    };
    let more = row.more.then(|| ONLY_THE_FIRST.to_owned());
    unreadable.into_iter().chain(more).collect()
}

// The dialogs.

/// What a key says when no plug-in window is in front.
pub const NO_PLUGIN_WINDOW: &str = "Open a plug-in window first.";
/// What it says in the Built-in Synth's window, which is no plug-in's.
pub const NO_SYNTH_PRESETS: &str = "The Built-in Synth has its five sounds and no presets.";
/// What it says in the window of a plug-in without presets (the looper).
pub const NO_PRESETS: &str = "This plug-in has no presets.";
/// Nothing is done to the presets of a slot while one is on its way in.
pub const STILL_LOADING: &str = "A preset is still loading. Try again when it is done.";

/// The plug-in a dialog is for, and its presets as they were listed last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetsOf {
    plugin: String,
    factory: Vec<String>,
    yours: Vec<OwnPresetRow>,
}

impl PresetsOf {
    /// The presets `row` of the plug-in called `plugin`.
    pub fn new(plugin: &str, row: &PluginPresetsRow) -> PresetsOf {
        PresetsOf {
            plugin: plugin.to_owned(),
            factory: row.factory.clone(),
            yours: row.yours.clone(),
        }
    }

    /// The user's presets that have `name`.
    fn called(&self, name: &PresetName) -> Vec<&OwnPresetRow> {
        let key = name.key();
        let same = |p: &&OwnPresetRow| p.name.to_lowercase() == key;
        self.yours.iter().filter(same).collect()
    }
}

/// A dialog about one of the user's presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetDialog {
    /// A name for the sound the plug-in has when Save is pressed.
    Save { of: PresetsOf },
    /// Another name for `preset`.
    Rename { of: PresetsOf, preset: OwnPresetRow },
    /// Whether `preset` goes to the Trash.
    Delete { of: PresetsOf, preset: OwnPresetRow },
}

/// What a dialog shows for the name in its field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogState {
    /// Whether the button can be pressed.
    pub can_save: bool,
    /// What the user should know first.
    pub note: Option<String>,
    /// What the button says.
    pub button: &'static str,
}

/// The button that puts a preset in another one's place. Like [`DELETE_IT`]
/// it is never the default.
pub const REPLACE: &str = "Replace";
pub const DELETE_IT: &str = "Delete";

impl PresetDialog {
    /// The command it runs; its title is the dialog's.
    pub fn command(&self) -> &'static str {
        match self {
            PresetDialog::Save { .. } => SAVE,
            PresetDialog::Rename { .. } => RENAME,
            PresetDialog::Delete { .. } => DELETE,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            PresetDialog::Save { .. } => "Save Preset",
            PresetDialog::Rename { .. } => "Rename Preset",
            PresetDialog::Delete { .. } => "Delete Preset",
        }
    }

    /// What it says while its files are written.
    pub fn working(&self) -> &'static str {
        match self {
            PresetDialog::Save { .. } => "Saving\u{2026}",
            PresetDialog::Rename { .. } => "Renaming\u{2026}",
            PresetDialog::Delete { .. } => "Deleting\u{2026}",
        }
    }

    /// The text its name field begins with; none: it has no field.
    pub fn first_text(&self) -> Option<&str> {
        match self {
            PresetDialog::Save { .. } => Some(""),
            PresetDialog::Rename { preset, .. } => Some(&preset.name),
            PresetDialog::Delete { .. } => None,
        }
    }

    /// What it shows with `text` in the field.
    pub fn check(&self, text: &str) -> DialogState {
        let state = |can_save, note, button| DialogState {
            can_save,
            note,
            button,
        };
        let (of, button) = match self {
            PresetDialog::Save { of } => (of, "Save"),
            PresetDialog::Rename { of, .. } => (of, "Rename"),
            PresetDialog::Delete { of, preset } => {
                let (plugin, name) = (&of.plugin, &preset.name);
                let asks = format!("Delete the {plugin} preset \"{name}\"? It goes to the Trash.");
                return state(true, Some(asks), DELETE_IT);
            }
        };
        if text.trim().is_empty() {
            return state(false, None, button);
        }
        let name = match new_preset_name(&of.factory, text) {
            Ok(name) => name,
            Err(why) => return state(false, Some(why), button),
        };
        if let PresetDialog::Rename { preset, .. } = self
            && name.as_str() == preset.name
        {
            return state(false, None, button);
        }
        let plugin = &of.plugin;
        let taken = format!("You already have a {plugin} preset with this name.");
        match (self, of.called(&name).as_slice()) {
            (_, []) => state(true, None, button),
            // Its own name, in other capitals.
            (PresetDialog::Rename { preset, .. }, [one]) if one.name == preset.name => {
                state(true, None, button)
            }
            (PresetDialog::Save { .. }, [_]) => {
                let note = format!("{taken} The old one goes to the Trash.");
                state(true, Some(note), REPLACE)
            }
            (PresetDialog::Save { .. }, _) => {
                let note = format!(
                    "You have more than one {plugin} preset with this name. Choose another name."
                );
                state(false, Some(note), button)
            }
            _ => state(false, Some(format!("{taken} Choose another name.")), button),
        }
    }

    /// What a press of the button answers, with `text` in the field: it
    /// differs when the button does, or the file it is about.
    pub fn question(&self, text: &str) -> String {
        let mark = match self {
            PresetDialog::Save { .. } => self.replaces(text),
            PresetDialog::Rename { preset, .. } | PresetDialog::Delete { preset, .. } => {
                Some(preset.mark.clone())
            }
        };
        format!("{} {}", self.check(text).button, mark.unwrap_or_default())
    }

    /// The alert when `why` cannot be told in it, with `text` in the field:
    /// the file work failed, or (`written`) it was done and only the song
    /// refused the news.
    pub fn alert(&self, text: &str, written: bool, why: &str) -> String {
        let (name, done) = match self {
            PresetDialog::Save { .. } => (text.trim(), "saved"),
            PresetDialog::Rename { preset, .. } => (preset.name.as_str(), "renamed"),
            PresetDialog::Delete { preset, .. } => (preset.name.as_str(), "deleted"),
        };
        if written {
            return format!(
                "The preset \"{name}\" was {done}, but the plug-in's window may not show it. {why}"
            );
        }
        format!("The preset \"{name}\" was not {done}. {why}")
    }

    /// The mark of the preset that saving as `text` replaces.
    pub fn replaces(&self, text: &str) -> Option<String> {
        let PresetDialog::Save { of } = self else {
            return None;
        };
        let name = PresetName::new(text).ok()?;
        match of.called(&name).as_slice() {
            [one] => Some(one.mark.clone()),
            _ => None,
        }
    }

    /// Begins what the button says, for slot `slot` and the name `text`.
    pub fn begin(
        &self,
        text: &str,
        doc: &DocumentModel,
        slot: u64,
    ) -> Result<PresetWork, ControlError> {
        match self {
            PresetDialog::Save { .. } => save(doc, slot, text, self.replaces(text)),
            PresetDialog::Rename { preset, .. } => {
                rename(doc, slot, &preset.name, text, preset.mark.clone())
            }
            PresetDialog::Delete { preset, .. } => {
                delete(doc, slot, &preset.name, preset.mark.clone())
            }
        }
    }

    /// The user's presets are `yours` now, with `text` in the field. What is
    /// renamed or deleted stays the preset that was picked, and a question
    /// to replace one stays about the file it was asked about: when that
    /// changed, the core refuses and the user is asked again.
    pub fn listed(&mut self, text: &str, yours: Vec<OwnPresetRow>) {
        if self.replaces(text).is_none() {
            self.set_yours(yours);
        }
    }

    fn set_yours(&mut self, yours: Vec<OwnPresetRow>) {
        let (PresetDialog::Save { of }
        | PresetDialog::Rename { of, .. }
        | PresetDialog::Delete { of, .. }) = self;
        of.yours = yours;
    }

    /// It failed with `text`, and not because of a file that is another one
    /// now ([`refused`](Self::refused)). The question stays about the file
    /// it was asked about, so that the core refuses the next try when that
    /// changed. Only a preset that is gone is no longer asked about.
    pub fn failed(&mut self, text: &str, yours: Vec<OwnPresetRow>) {
        let mut now = self.clone();
        now.set_yours(yours);
        if self.replaces(text).is_none() || now.replaces(text).is_none() {
            *self = now;
        }
    }

    /// The core refused as another file has the name now ([`asks_again`]),
    /// and the user's presets are `yours`: the user reads why, and is asked
    /// again about the one that has the name.
    ///
    /// [`asks_again`]: PresetDone::asks_again
    pub fn refused(&mut self, yours: Vec<OwnPresetRow>) {
        if let PresetDialog::Rename { preset, .. } | PresetDialog::Delete { preset, .. } = self {
            let same: Vec<_> = yours.iter().filter(|p| p.name == preset.name).collect();
            if let [one] = same.as_slice() {
                *preset = (*one).clone();
            }
        }
        self.set_yours(yours);
    }
}
