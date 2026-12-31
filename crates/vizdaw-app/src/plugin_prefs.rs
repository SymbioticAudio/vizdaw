//! The app's plug-in settings (Swift `PluginSettings` and
//! `PluginSettingsCommands`): "Put an EQ on new channels", which EQ that
//! is, and "Install Multi-Q for other apps". They belong to the machine,
//! so they live in the preferences (`newChannelEq` and
//! `newChannelEqPlugin`), are pushed to the core at launch, and on every
//! change go to the core first and are saved after. Decoding is tolerant:
//! a damaged choice is Channel EQ (plugin-suite Task 9) and its key is
//! removed. A stored VST3
//! choice is kept (Swift dropped it).

use std::path::Path;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use serde_json::{Value, json};
use vizdaw_ffi::VizError;
use vizdaw_ffi::bundled::DefaultEqRow;
use vizdaw_ffi::catalog::{CatalogRowFfi, PluginKindTag, PluginStatusRow};
use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow};

use crate::alerts::error_message;
use crate::commands::Ran;
use crate::plugin_panel::PANELS_KEY;
use crate::plugins::FORMATS;
use crate::prefs::Prefs;
use crate::session::CoreCalls;

/// The preferences key of the switch (Swift "VizDAW.newChannelEq").
pub const NEW_CHANNEL_EQ_KEY: &str = "newChannelEq";
/// The preferences key of the chosen EQ: `{"format","id","name"}`; absent
/// is the built-in Channel EQ (plugin-suite Task 9).
pub const EQ_KEY: &str = "newChannelEqPlugin";
/// The preferences key of the plug-in pickers' closed folders: the
/// formats' names (`["au"]`); absent, every folder is open.
pub const CLOSED_FOLDERS_KEY: &str = "closedPluginFolders";
/// The preferences key of the formats switched off, as names
/// (`["vst3"]`); absent, every format is on.
pub const FORMATS_OFF_KEY: &str = "pluginFormatsOff";
/// Multi-Q's own CLAP ID: an ordinary choice, listed first where usable.
pub const MULTIQ_CLAP_ID: &str = "com.dusk-audio.multi-q";
/// The EQ new channels get with no choice (plugin-suite Task 9).
pub const CHANNEL_EQ_NAME: &str = "Channel EQ";
/// `plugins.default_eq`'s reference of the built-in Channel EQ.
pub const CHANNEL_EQ_REF: &str = "builtin:channel-eq";
/// The line shown, and the install's answer, when the build has no EQ.
pub const NO_BUNDLED_EQ: &str = "This build of VizDAW has no bundled EQ.";
/// The core's sentence for a build without the AU.
pub const NOT_IN_THIS_BUILD: &str = "Multi-Q is not in this build of VizDAW.";
/// The commands `run_plugins` handles.
pub const PLUGIN_COMMANDS: &[&str] = &[
    "plugins.new_channel_eq",
    "plugins.install_multiq",
    "plugins.default_eq",
    "plugins.show_panels",
    SHOW_PRESETS_FOLDER,
];
/// Shows the folder of the user's presets in the file manager.
pub const SHOW_PRESETS_FOLDER: &str = "plugins.show_presets_folder";

/// What [`PluginPrefs::read`] found: the installed effects and the
/// core's note.
#[derive(Debug, Clone, Default)]
pub struct EqRead {
    pub choices: Vec<CatalogRowFfi>,
    pub note: Option<String>,
}

/// What the Install button's call came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    /// Installed; the bundle's path.
    Installed(String),
    /// Something is in the way: ask before replacing it.
    AskReplace,
    /// Why it failed (also the `status`).
    Failed(String),
}

/// The plug-in settings the app keeps.
#[derive(Debug, Clone)]
pub struct PluginPrefs {
    new_channel_eq: bool,
    /// Built-ins show their panel.
    show_panels: bool,
    default_eq: Option<DefaultEqRow>,
    eq_choices: Vec<CatalogRowFfi>,
    note: Option<String>,
    status: Option<String>,
    bundled_eq_name: Option<String>,
    bundled_au_present: bool,
    install_destination: Option<String>,
    problem: Option<String>,
    closed_folders: Vec<PluginFormatTag>,
    formats_off: Vec<PluginFormatTag>,
}

/// The format's name in the stored choice and the command's prefix.
pub fn format_name(f: PluginFormatTag) -> &'static str {
    match f {
        PluginFormatTag::Au => "au",
        PluginFormatTag::Clap => "clap",
        PluginFormatTag::Vst3 => "vst3",
        PluginFormatTag::Builtin => "builtin",
    }
}

fn format_of(name: &str) -> Option<PluginFormatTag> {
    match name {
        "au" => Some(PluginFormatTag::Au),
        "clap" => Some(PluginFormatTag::Clap),
        "vst3" => Some(PluginFormatTag::Vst3),
        "builtin" => Some(PluginFormatTag::Builtin),
        _ => None,
    }
}

/// The stored choice in `v`; any other shape is `None`.
fn read_eq(v: &Value) -> Option<DefaultEqRow> {
    let text = |k: &str| v.get(k)?.as_str().map(str::to_owned);
    let (id, name) = (text("id")?, text("name")?);
    if id.is_empty() || id.contains('\0') || name.contains('\0') {
        return None;
    }
    Some(DefaultEqRow {
        format: format_of(&text("format")?)?,
        id,
        name,
    })
}

/// The formats stored under `key`; a damaged value is none, an unknown
/// name is left out.
fn read_formats(prefs: &Prefs, key: &str) -> Vec<PluginFormatTag> {
    let names = prefs.raw(key).and_then(Value::as_array);
    let stored = |f: &PluginFormatTag| {
        names.is_some_and(|n| n.iter().any(|v| v.as_str() == Some(format_name(*f))))
    };
    FORMATS.into_iter().filter(stored).collect()
}

/// Stores `formats` under `key` (none: nothing is stored).
fn write_formats(prefs: &mut Prefs, key: &str, formats: &[PluginFormatTag]) -> Result<(), String> {
    if formats.is_empty() {
        return prefs.remove_raw(key);
    }
    let names: Vec<&str> = formats.iter().map(|f| format_name(*f)).collect();
    prefs.set_raw(key, json!(names))
}

/// `formats` with `format` in it or not.
fn with_format(
    formats: &[PluginFormatTag],
    format: PluginFormatTag,
    held: bool,
) -> Vec<PluginFormatTag> {
    let holds = |f: &PluginFormatTag| {
        if *f == format {
            held
        } else {
            formats.contains(f)
        }
    };
    FORMATS.into_iter().filter(holds).collect()
}

/// The picker's items from the catalog's rows: usable (ok or not yet
/// validated), enabled effects with an ID, of a format that is on, Multi-Q
/// first when usable (plugin-suite Task 9: an ordinary choice). The
/// built-ins are left out: Channel EQ is the picker's own first item.
pub fn eq_choices_from(rows: &[CatalogRowFfi]) -> Vec<CatalogRowFfi> {
    let mut out: Vec<CatalogRowFfi> = rows
        .iter()
        .filter(|r| {
            r.kind == Some(PluginKindTag::Effect)
                && r.enabled
                && !r.format_off
                && !r.plugin.id.is_empty()
                && r.plugin.format != PluginFormatTag::Builtin
                && matches!(
                    r.status,
                    PluginStatusRow::Ok | PluginStatusRow::NotValidated
                )
        })
        .cloned()
        .collect();
    // Multi-Q first; the rest keep their order.
    out.sort_by_key(|r| !is_multiq(&r.plugin));
    out
}

/// Whether `plugin` is Multi-Q's CLAP.
pub fn is_multiq(plugin: &PluginRefRow) -> bool {
    plugin.format == PluginFormatTag::Clap && plugin.id == MULTIQ_CLAP_ID
}

/// The choice `plugin` is.
pub fn eq_of(plugin: &PluginRefRow) -> DefaultEqRow {
    DefaultEqRow {
        format: plugin.format,
        id: plugin.id.clone(),
        name: plugin.name.clone(),
    }
}

impl Default for PluginPrefs {
    /// Before the preferences are read: the switch on, Channel EQ,
    /// nothing pushed.
    fn default() -> Self {
        PluginPrefs {
            new_channel_eq: true,
            show_panels: true,
            default_eq: None,
            eq_choices: Vec::new(),
            note: None,
            status: None,
            bundled_eq_name: None,
            bundled_au_present: false,
            install_destination: None,
            problem: None,
            closed_folders: Vec::new(),
            formats_off: Vec::new(),
        }
    }
}

impl PluginPrefs {
    /// The settings in `prefs`, pushed to the core now (call it before any
    /// document opens). A damaged choice is Channel EQ and is removed from
    /// `prefs`; a failed removal leaves it for the next launch.
    pub fn load(prefs: &mut Prefs, core: &dyn CoreCalls) -> PluginPrefs {
        let new_channel_eq = prefs
            .raw(NEW_CHANNEL_EQ_KEY)
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let show_panels = prefs
            .raw(PANELS_KEY)
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let default_eq = match prefs.raw(EQ_KEY) {
            None => None,
            Some(v) => {
                let row = read_eq(v);
                if row.is_none() {
                    let _ = prefs.remove_raw(EQ_KEY);
                }
                row
            }
        };
        let formats_off = read_formats(prefs, FORMATS_OFF_KEY);
        core.set_plugin_formats_off(formats_off.clone());
        core.set_new_channel_eq(new_channel_eq);
        core.set_default_eq(default_eq.clone());
        PluginPrefs {
            new_channel_eq,
            show_panels,
            default_eq,
            eq_choices: Vec::new(),
            note: None,
            status: None,
            bundled_eq_name: core.bundled_eq_name(),
            bundled_au_present: core.bundled_au_present(),
            install_destination: None,
            problem: None,
            closed_folders: read_formats(prefs, CLOSED_FOLDERS_KEY),
            formats_off,
        }
    }

    /// Built-in plug-ins show their panel (else the parameter list).
    pub fn show_panels(&self) -> bool {
        self.show_panels
    }

    /// Shows the built-ins' panels, or their lists, and saves it (a failed
    /// write is the error; the choice holds for this run).
    pub fn set_show_panels(&mut self, on: bool, prefs: &mut Prefs) -> Result<(), String> {
        self.show_panels = on;
        prefs.set_raw(PANELS_KEY, Value::Bool(on))
    }

    /// The formats switched off (Settings › Plug-ins).
    pub fn formats_off(&self) -> &[PluginFormatTag] {
        &self.formats_off
    }

    pub fn format_on(&self, format: PluginFormatTag) -> bool {
        !self.formats_off.contains(&format)
    }

    /// Switches `format` on or off: the core takes it, then it is saved
    /// (a failed write is the error, and the core keeps it for this run).
    /// The caller tells the catalog's readers
    /// ([`AppPlugins::format_switched`](crate::plugins::AppPlugins::format_switched)).
    pub fn set_format_on(
        &mut self,
        format: PluginFormatTag,
        on: bool,
        prefs: &mut Prefs,
        core: &dyn CoreCalls,
    ) -> Result<(), String> {
        self.formats_off = with_format(&self.formats_off, format, !on);
        core.set_plugin_formats_off(self.formats_off.clone());
        self.note = core.default_eq_note();
        let saved = write_formats(prefs, FORMATS_OFF_KEY, &self.formats_off);
        self.problem = saved.clone().err();
        saved
    }

    /// The formats whose folders the plug-in pickers show closed.
    pub fn closed_folders(&self) -> &[PluginFormatTag] {
        &self.closed_folders
    }

    /// Opens or closes `format`'s folder in every plug-in picker, for this
    /// run even when the write fails.
    pub fn set_folder_open(
        &mut self,
        format: PluginFormatTag,
        open: bool,
        prefs: &mut Prefs,
    ) -> Result<(), String> {
        self.closed_folders = with_format(&self.closed_folders, format, !open);
        write_formats(prefs, CLOSED_FOLDERS_KEY, &self.closed_folders)
    }

    /// Where installs go (`None`, the app's: the user's Components
    /// folder); tests give a temporary folder.
    pub fn set_install_destination(&mut self, dest: Option<String>) {
        self.install_destination = dest;
    }

    /// Why the last save failed (the core has the change for this run).
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn new_channel_eq(&self) -> bool {
        self.new_channel_eq
    }

    pub fn default_eq(&self) -> Option<&DefaultEqRow> {
        self.default_eq.as_ref()
    }

    /// The name the caption gives the EQ new channels get.
    pub fn default_eq_name(&self) -> &str {
        self.default_eq
            .as_ref()
            .map_or(CHANNEL_EQ_NAME, |c| &c.name)
    }

    /// The installed effects the picker offers, as last read by `refresh`.
    pub fn eq_choices(&self) -> &[CatalogRowFfi] {
        &self.eq_choices
    }

    /// The choice is Channel EQ, or one of the `eq_choices` (by format and
    /// ID).
    pub fn default_eq_available(&self) -> bool {
        self.default_eq.as_ref().is_none_or(|c| {
            self.eq_choices
                .iter()
                .any(|r| r.plugin.format == c.format && r.plugin.id == c.id)
        })
    }

    /// The core's line under the picker (the fallback), as last read.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// "Installed in <folder>." or why the install failed.
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub fn bundled_eq_name(&self) -> Option<&str> {
        self.bundled_eq_name.as_deref()
    }

    pub fn bundled_au_present(&self) -> bool {
        self.bundled_au_present
    }

    /// Turns the switch on or off: the core takes it, it is shown and the
    /// core's note is read again; then it is saved (a failed write is the
    /// error, and the core keeps the value for this run).
    pub fn set_new_channel_eq(
        &mut self,
        on: bool,
        prefs: &mut Prefs,
        core: &dyn CoreCalls,
    ) -> Result<(), String> {
        core.set_new_channel_eq(on);
        self.new_channel_eq = on;
        self.note = core.default_eq_note();
        let saved = prefs.set_raw(NEW_CHANNEL_EQ_KEY, Value::Bool(on));
        self.problem = saved.clone().err();
        saved
    }

    /// Chooses the EQ new channels get (`None`: Channel EQ, which stores
    /// nothing): the core takes it, then it is saved.
    pub fn set_default_eq(
        &mut self,
        choice: Option<DefaultEqRow>,
        prefs: &mut Prefs,
        core: &dyn CoreCalls,
    ) -> Result<(), String> {
        core.set_default_eq(choice.clone());
        self.note = core.default_eq_note();
        let saved = match &choice {
            Some(c) => prefs.set_raw(
                EQ_KEY,
                json!({"format": format_name(c.format), "id": c.id, "name": c.name}),
            ),
            None => prefs.remove_raw(EQ_KEY),
        };
        self.default_eq = choice;
        self.problem = saved.clone().err();
        saved
    }

    /// Reads the installed effects and the core's note again (the tab
    /// appearing, a command about to match against them). It reads the
    /// catalogue: a UI thread calls [`PluginPrefs::read`] elsewhere and
    /// [`PluginPrefs::apply_read`] itself.
    pub fn refresh(&mut self, core: &dyn CoreCalls) {
        self.apply_read(Self::read(core));
    }

    /// The read half of [`PluginPrefs::refresh`]; it may block.
    pub fn read(core: &dyn CoreCalls) -> EqRead {
        EqRead {
            choices: core.eq_choices(),
            note: core.default_eq_note(),
        }
    }

    /// The other half: takes what [`PluginPrefs::read`] found.
    pub fn apply_read(&mut self, read: EqRead) {
        self.eq_choices = read.choices;
        self.note = read.note;
    }

    /// Where installs go (`None`: the user's Components folder).
    pub fn install_destination(&self) -> Option<&str> {
        self.install_destination.as_deref()
    }

    /// Whether the Install button can do anything: the build has the
    /// bundled EQ and its AU.
    pub fn can_install(&self) -> bool {
        self.bundled_eq_name.is_some() && self.bundled_au_present
    }

    /// The end of an install the core call of which ran elsewhere (it
    /// copies a bundle, so it may block): sets `status` as
    /// [`PluginPrefs::install`] does.
    pub fn finish_install(&mut self, result: Result<String, VizError>) -> InstallOutcome {
        match self.record_install(result) {
            Ok(path) => InstallOutcome::Installed(path),
            Err(VizError::Exists { .. }) => {
                self.status = None;
                InstallOutcome::AskReplace
            }
            Err(e) => {
                let m = error_message(&e);
                self.status = Some(m.clone());
                InstallOutcome::Failed(m)
            }
        }
    }

    fn record_install(&mut self, result: Result<String, VizError>) -> Result<String, VizError> {
        let path = result?;
        let folder = Path::new(&path)
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.status = Some(format!("Installed in {folder}."));
        Ok(path)
    }

    /// The Install button (and the Replace answer): something in the way
    /// is `AskReplace`; any other failure lands in `status`.
    pub fn install(&mut self, replace: bool, core: &dyn CoreCalls) -> InstallOutcome {
        if self.bundled_eq_name.is_none() {
            self.status = Some(NO_BUNDLED_EQ.into());
            return InstallOutcome::Failed(NO_BUNDLED_EQ.into());
        }
        let result = core.install_multiq(self.install_destination.clone(), replace);
        self.finish_install(result)
    }

    /// Installs into the destination and sets `status`; a failure is
    /// returned and asks nothing. Ok: the installed bundle's path.
    pub fn install_quietly(
        &mut self,
        replace: bool,
        core: &dyn CoreCalls,
    ) -> Result<String, VizError> {
        let result = core.install_multiq(self.install_destination.clone(), replace);
        self.record_install(result)
    }
}

const DEFAULT_EQ_USAGE: &str =
    "`plugin` is builtin:channel-eq, multi-q, clap:<id> or au:<type/subtype/manufacturer>";

/// Runs `plugins.new_channel_eq`, `plugins.install_multiq` or
/// `plugins.default_eq`; they need no document and open nothing. An
/// install over something in the way is `dialog_required` "Replace"
/// unless `replace` is set; a build without Multi-Q is `unavailable`.
pub fn run_plugins(
    id: &str,
    args: &[(String, ArgValue)],
    model: &mut PluginPrefs,
    prefs: &mut Prefs,
    core: &dyn CoreCalls,
) -> Result<Ran, ControlError> {
    run_plugins_with(id, args, model, prefs, core, Step::Whole)
}

/// How much of a command's slow work has been done elsewhere.
pub enum Step {
    /// None: `run_plugins_with` does it all.
    Whole,
    /// `plugins.default_eq`'s catalogue read, done.
    Read(EqRead),
    /// `plugins.install_multiq`'s copy, done.
    Installed(Result<String, VizError>),
    /// `plugins.show_presets_folder`'s folder, made if it was missing.
    Folder(Result<String, VizError>),
}

/// The `replace` flag of `plugins.install_multiq`, and the refusal when the
/// build cannot install: what a caller checks before it starts the copy.
pub fn install_request(
    args: &[(String, ArgValue)],
    model: &PluginPrefs,
) -> Result<bool, ControlError> {
    if !model.can_install() {
        return Err(ControlError::new(ErrorCode::Unavailable, NOT_IN_THIS_BUILD));
    }
    Ok(args
        .iter()
        .any(|(n, v)| n == "replace" && matches!(v, ArgValue::Flag(true))))
}

/// [`run_plugins`] with its slow work (the catalogue read of
/// `plugins.default_eq`, the copy of `plugins.install_multiq`) done
/// already, so a caller can run it off its UI thread.
pub fn run_plugins_with(
    id: &str,
    args: &[(String, ArgValue)],
    model: &mut PluginPrefs,
    prefs: &mut Prefs,
    core: &dyn CoreCalls,
    step: Step,
) -> Result<Ran, ControlError> {
    let find = |name: &str| args.iter().find(|(n, _)| n == name).map(|(_, v)| v);
    let flag = |name: &str| match find(name) {
        Some(ArgValue::Flag(f)) => Some(*f),
        _ => None,
    };
    let ran = |status: String| Ran {
        undo: None,
        status: Some(status),
        focus: None,
        open_mixer_window: false,
        open_modify_panel: false,
        open_editor_window: None,
        job: None,
        open_media_pool: false,
        open_notes: None,
        did_turn_off: false,
    };
    let write = |r: Result<(), String>| r.map_err(|m| ControlError::new(ErrorCode::Failed, m));
    match id {
        "plugins.show_panels" => {
            let on = flag("on").unwrap_or(!model.show_panels());
            write(model.set_show_panels(on, prefs))?;
            Ok(ran(format!(
                "built-in plug-ins show {}",
                if on { "panels" } else { "lists" }
            )))
        }
        // The caller shows it: the status is the folder.
        SHOW_PRESETS_FOLDER => {
            let folder = match step {
                Step::Folder(r) => r,
                _ => core.presets_folder(),
            };
            let folder = folder.map_err(|e| crate::commands::from_viz(&e))?;
            Ok(ran(folder))
        }
        "plugins.new_channel_eq" => {
            let on = flag("on").ok_or_else(|| ControlError::params(id, "`on` is required"))?;
            write(model.set_new_channel_eq(on, prefs, core))?;
            Ok(ran(format!(
                "new-channel EQ {}",
                if on { "on" } else { "off" }
            )))
        }
        "plugins.install_multiq" => {
            let replace = install_request(args, model)?;
            let result = match step {
                Step::Installed(r) => r,
                _ => core.install_multiq(model.install_destination.clone(), replace),
            };
            match model.record_install(result) {
                Ok(path) => Ok(ran(path)),
                Err(VizError::Exists { .. }) => Err(ControlError::dialog("Replace", &["replace"])),
                Err(VizError::Model { message }) if message == NOT_IN_THIS_BUILD => {
                    Err(ControlError::new(ErrorCode::Unavailable, message))
                }
                Err(e) => Err(ControlError::new(
                    ErrorCode::Failed,
                    format!("Install Failed: {}", error_message(&e)),
                )),
            }
        }
        "plugins.default_eq" => {
            let Some(ArgValue::Text(plugin)) = find("plugin") else {
                return Err(ControlError::params(id, "`plugin` is required"));
            };
            // Plugin-suite Task 9: no choice is Channel EQ; Multi-Q is an
            // ordinary choice (the core falls back, with its note, where
            // its bundle is not usable).
            if plugin == CHANNEL_EQ_REF {
                write(model.set_default_eq(None, prefs, core))?;
                return Ok(ran(format!("default EQ {CHANNEL_EQ_NAME}")));
            }
            if plugin == "multi-q" {
                let mq = DefaultEqRow {
                    format: PluginFormatTag::Clap,
                    id: MULTIQ_CLAP_ID.into(),
                    name: "Multi-Q".into(),
                };
                write(model.set_default_eq(Some(mq), prefs, core))?;
                return Ok(ran("default EQ Multi-Q".into()));
            }
            let bad = || ControlError::params(id, DEFAULT_EQ_USAGE);
            let (prefix, plugin_id) = plugin.split_once(':').ok_or_else(bad)?;
            let format = format_of(prefix)
                .filter(|f| *f != PluginFormatTag::Builtin)
                .ok_or_else(bad)?;
            if plugin_id.is_empty() || plugin.contains('\0') {
                return Err(bad());
            }
            match step {
                Step::Read(r) => model.apply_read(r),
                _ => model.refresh(core),
            }
            let row = model
                .eq_choices()
                .iter()
                .find(|r| r.plugin.format == format && r.plugin.id == plugin_id)
                .map(|r| eq_of(&r.plugin))
                .ok_or_else(|| {
                    ControlError::new(
                        ErrorCode::UnknownId,
                        format!("No installed effect is {plugin}."),
                    )
                })?;
            let name = row.name.clone();
            write(model.set_default_eq(Some(row), prefs, core))?;
            Ok(ran(format!("default EQ {name}")))
        }
        _ => Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("There is no command {id}."),
        )),
    }
}
