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
//! [`PresetMenu`] is the Preset menu of a plug-in window, all but drawn.

use core_control::registry::{self, ArgValue};
use core_control::{ControlError, ErrorCode};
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
