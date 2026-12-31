//! The preset commands (`mixer.load_preset`, `mixer.save_preset`,
//! `mixer.rename_preset`, `mixer.delete_preset`): they name a preset where
//! the plug-in window's menu has the mark of a row, and Co-Producer's go by
//! what its preview read.

use super::*;
use crate::translate::args::{need_id, need_text, opt_flag, opt_text};
use crate::translate::midi::{FileDigest, note_read};
use core_control::registry::PRESET_IDS;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, PoisonError};

const LOAD: &str = "mixer.load_preset";
const SAVE: &str = "mixer.save_preset";
const RENAME: &str = "mixer.rename_preset";

/// How long Co-Producer waits for another running copy: its calls run on
/// the UI thread.
pub(super) const CALL_WAIT: Duration = Duration::from_secs(1);

/// Whether `id` is one of the four.
pub fn is_command(id: &str) -> bool {
    id == LOAD || PRESET_IDS.contains(&id)
}

/// How many saves, renames and deletes are under way in this process.
static WRITES: Mutex<usize> = Mutex::new(0);
static WRITTEN: Condvar = Condvar::new();

/// Counts as a write under way until it is dropped.
#[derive(Debug)]
pub(super) struct Underway(());

impl Underway {
    pub(super) fn begin() -> Underway {
        *WRITES.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Underway(())
    }
}

impl Drop for Underway {
    fn drop(&mut self) {
        *WRITES.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        WRITTEN.notify_all();
    }
}

/// Waits until no preset is being saved, renamed or deleted, at most
/// `limit`: what quitting does first. False when one still is. The work
/// needs no main thread to end.
pub fn wait_for_preset_writes(limit: Duration) -> bool {
    let writes = WRITES.lock().unwrap_or_else(PoisonError::into_inner);
    let (writes, _) = WRITTEN
        .wait_timeout_while(writes, limit, |n| *n > 0)
        .unwrap_or_else(PoisonError::into_inner);
    *writes == 0
}

/// The user's presets.
pub(super) fn store(trash: Option<PathBuf>) -> PresetStore {
    PresetStore::new(recovery::support_dir().join("Presets"), trash)
}

/// The names of the user's presets for `plugin`, read from the files.
pub(crate) fn own_names(plugin: &PluginRef) -> Vec<String> {
    if is_looper(plugin) {
        return Vec::new();
    }
    let presets = store(None).list(plugin).presets.into_iter();
    presets.map(|h| h.name.as_str().to_owned()).collect()
}

/// What a preview's token knows preset `name` of `plugin` by, among the
/// files the preview read. It is no path of a file: another file may have
/// the preset by then.
fn key_of(plugin: &PluginRef, name: &PresetName) -> PathBuf {
    let (format, id) = key(plugin);
    PathBuf::from(format!("preset:{format:?}:{id}:{}", name.key()))
}

/// The mark the preview read for preset `name`; without one the preview
/// did not show it, and nothing may be done with it.
fn shown_mark(
    files: &[FileDigest],
    plugin: &PluginRef,
    name: &PresetName,
) -> Result<FileMark, VizError> {
    let key = key_of(plugin, name);
    let seen = files.iter().rev().find(|(k, _)| *k == key);
    seen.map(|(_, digest)| FileMark::from_bytes(*digest))
        .ok_or_else(|| changed(name))
}

/// What Co-Producer hears when a preset is not the one the preview showed.
pub(super) fn changed(name: &PresetName) -> VizError {
    bad(format!(
        "The preset \"{}\" changed since the preview; preview again.",
        name.as_str()
    ))
}

fn named(plugin: &PluginRef, name: &str) -> Result<PresetName, VizError> {
    PresetName::new(name).map_err(|_| gone(plugin, &shown_name(name)))
}

/// The user's preset `name` for `plugin`, whole, for a preview that will
/// load it.
pub(crate) fn read_for_preview(plugin: &PluginRef, name: &str) -> Result<PresetFile, VizError> {
    let name = named(plugin, name)?;
    let store = store(None).waiting(CALL_WAIT);
    let (file, mark) = store.load(plugin, &name, None).map_err(|e| {
        let e = match e {
            StoreError::Gone => why_gone(&store, plugin, &name),
            e => e,
        };
        store_error(e, plugin, &name, false)
    })?;
    note_read(key_of(plugin, &name), mark.bytes());
    Ok(file)
}

/// What the steps of a plan, up to one, do to the names of the user's
/// presets. The files are as they were while it is previewed.
#[derive(Debug, Default)]
pub(crate) struct Planned {
    /// Those that are renamed or deleted ([`key_of`]).
    gone: HashSet<PathBuf>,
    /// The names that others get.
    given: HashSet<PathBuf>,
}

impl Planned {
    /// Refuses preset `name` when an earlier step touches it: the file is
    /// not the one the preview can read.
    fn check(&self, plugin: &PluginRef, name: &PresetName) -> Result<(), VizError> {
        let (key, shown) = (key_of(plugin, name), shown_name(name.as_str()));
        if self.given.contains(&key) {
            return Err(bad(format!(
                "The preset \"{shown}\" gets its name from an earlier step of this plan: use it in the next plan. Nothing was changed."
            )));
        }
        if self.gone.contains(&key) {
            return Err(bad(format!(
                "The preset \"{shown}\" is renamed or deleted by an earlier step of this plan. Nothing was changed."
            )));
        }
        Ok(())
    }

    /// [`Planned::check`] for a `mixer.load_preset` with `args`. What else
    /// is wrong with them is for its translator to say.
    pub(crate) fn check_load(
        &self,
        doc: &Document,
        args: &[(String, ArgValue)],
    ) -> Result<(), VizError> {
        let (Ok(slot), Ok(preset)) = (need_id(LOAD, args, "slot"), need_text(LOAD, args, "preset"))
        else {
            return Ok(());
        };
        let Ok((_, plugin)) = slot_with_presets(doc, slot) else {
            return Ok(());
        };
        let from = opt_text(LOAD, args, "from")?;
        let factory = from != Some("yours") && factory_name(&plugin, preset).is_some();
        match PresetName::new(preset) {
            Ok(name) if !factory && from != Some("factory") => self.check(&plugin, &name),
            _ => Ok(()),
        }
    }
}

/// What `mixer.rename_preset` or `mixer.delete_preset` will do, as the sheet
/// says it, after the steps in `planned`, which it joins.
pub(crate) fn preview(
    planned: &mut Planned,
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<String, VizError> {
    let (_, plugin) = slot_with_presets(doc, need_id(id, args, "slot")?)?;
    let name = named(&plugin, need_text(id, args, "preset")?)?;
    planned.check(&plugin, &name)?;
    let store = store(None);
    let mark =
        marked(&store, &plugin, &name, None).map_err(|e| store_error(e, &plugin, &name, false))?;
    let of = shown_name(&plugin.name);
    let shown = shown_name(name.as_str());
    let line = if id == RENAME {
        let to = new_name(&plugin, need_text(id, args, "name")?)?;
        // Only its capitals may change.
        if to.key() != name.key() {
            let key = key_of(&plugin, &to);
            let free = match store.only(&plugin, &to) {
                Ok(_) => planned.gone.contains(&key),
                Err(StoreError::Several) => false,
                Err(StoreError::Gone) => true,
                Err(e) => return Err(store_error(e, &plugin, &to, false)),
            };
            if !free || planned.given.contains(&key) {
                return Err(store_error(StoreError::Taken(mark), &plugin, &to, false));
            }
        }
        planned.given.insert(key_of(&plugin, &to));
        let to = shown_name(to.as_str());
        format!("Rename the {of} preset \"{shown}\" to \"{to}\"")
    } else {
        format!("Delete the {of} preset \"{shown}\" (to the Trash)")
    };
    note_read(key_of(&plugin, &name), mark.bytes());
    planned.gone.insert(key_of(&plugin, &name));
    Ok(line)
}

impl Session {
    /// Begins preset command `id` with `args` (validated by the registry):
    /// [`PresetWork::run`] and [`Session::preset_finish`] do the rest, as
    /// for the plug-in window's menu. A preset is found by its name; when
    /// two have it, a load takes the first, and a rename or a delete is
    /// refused. With `replace`, a save replaces what has the name.
    ///
    /// Inside a Co-Producer call nothing is replaced, and a load, a rename
    /// and a delete take only the very file its preview read.
    pub fn preset_command(
        &self,
        id: &str,
        args: &[(String, ArgValue)],
    ) -> Result<PresetWork, VizError> {
        ffi_guard(|| {
            not_nested()?;
            let slot = need_id(id, args, "slot")?;
            let name = || need_text(id, args, "name");
            if id == SAVE {
                let over = opt_flag(id, args, "replace")?.unwrap_or(false);
                if over && self.lock_inner().history.acting() {
                    return Err(bad("Co-Producer never replaces a file."));
                }
                let mut work = self.preset_save(slot, name()?.to_owned(), None)?;
                if let Ask::Save { over: o, .. } = &mut work.ask {
                    *o = over;
                }
                return Ok(work);
            }
            let inner = self.lock_inner();
            let (_, plugin) = preset_slot(&inner, slot)?;
            let preset = need_text(id, args, "preset")?;
            if id == LOAD {
                let from = opt_text(id, args, "from")?;
                let factory = factory_name(&plugin, preset).filter(|_| from != Some("yours"));
                if let Some(factory) = factory {
                    // Its values go into the song whether or not the
                    // plug-in runs yet.
                    return self.preset_work(&inner, slot, Ask::Factory(factory));
                }
                if from == Some("factory") {
                    return Err(gone(&plugin, &shown_name(preset)));
                }
            }
            let preset = named(&plugin, preset)?;
            let acting = inner.history.acting();
            let mark = acting
                .then(|| shown_mark(&inner.co_producer_files, &plugin, &preset))
                .transpose()?;
            let mut work = if id == LOAD {
                drop(inner);
                let mark = mark.map(FileMark::to_hex);
                let from = Some(PresetFrom::Yours);
                self.preset_load(slot, preset.as_str().to_owned(), from, mark)?
            } else {
                let ask = match id {
                    RENAME => Ask::Rename(preset, new_name(&plugin, name()?)?, mark),
                    _ => Ask::Delete(preset, mark),
                };
                self.preset_work(&inner, slot, ask)?
            };
            work.shown = acting;
            Ok(work)
        })
    }

    /// A preset command from its beginning to its end, on this thread:
    /// Co-Producer's, whose plan runs in one stretch, and a factory preset,
    /// which has no file.
    pub(crate) fn run_preset(
        &self,
        id: &str,
        args: &[(String, ArgValue)],
    ) -> Result<DocSnapshot, VizError> {
        self.preset_finish(self.preset_command(id, args)?.run())
    }

    /// The folder of the user's presets for the plug-in in slot `slot`,
    /// without one that of all presets; made if it is not there.
    pub fn presets_folder(&self, slot: u64) -> Result<String, VizError> {
        ffi_guard(|| {
            let (_, plugin) = preset_slot(&self.lock_inner(), slot)?;
            folder(Some(&plugin))
        })
    }
}

/// The folder of all the user's presets; made if it is not there.
pub fn all_presets_folder() -> Result<String, VizError> {
    folder(None)
}

fn folder(plugin: Option<&PluginRef>) -> Result<String, VizError> {
    let dir = store(None).folder(plugin).map_err(|e| VizError::Io {
        message: format!("The presets folder could not be made ({e})."),
    })?;
    Ok(dir.to_string_lossy().into_owned())
}
