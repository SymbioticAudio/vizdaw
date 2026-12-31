//! Presets in a song: the factory ones and the user's own (session tools
//! design §4).
//!
//! A file may be slow, and another running copy may hold the presets for
//! seconds, so nothing here touches one on the main thread. Every action
//! has three parts:
//!
//! 1. `preset_list`, `preset_load`, `preset_save`, `preset_rename` or
//!    `preset_delete` (main thread) checks what can be checked at once,
//!    reads the sound to save, and gives a [`PresetWork`];
//! 2. [`PresetWork::run`] (a worker) reads or writes the files and lists
//!    them again;
//! 3. [`Session::preset_finish`] (main thread) takes the result into the
//!    song. The slot may be gone by then, or hold another plug-in: it looks
//!    again.
//!
//! Which preset a slot shows is remembered beside the song's settings for
//! the slot, so it comes back with Undo and goes with any change. It is not
//! in the song.

use super::{Inner, Session, edit_open_busy};
use crate::co_producer::CHANGED;
use crate::error::VizError;
use crate::guard::ffi_guard;
use crate::plugins;
use crate::presets::{
    FileError, FileMark, NameError, PresetFile, PresetList, PresetName, PresetStore, StoreError,
    file_stem, read_header,
};
use crate::recovery;
use crate::snapshot::{CurrentPreset, DocSnapshot, OwnPresetRow, PluginPresetsRow, PresetFrom};
use core_control::registry::ArgValue;
use core_host::builtin;
use core_host::{SlotState, Sound, SoundError};
use core_model::automation::{automated_params, slot_params};
use core_model::document::Document;
use core_model::ids::{PluginInstanceId, StateBlobId};
use core_model::looper::is_looper;
use core_model::mixer::{ParamId, PluginFormat, PluginRef};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// The undo step of a load.
const LOAD_LABEL: &str = "Load Preset";
/// How many presets are remembered for a slot.
const MAX_SHOWN: usize = 32;
/// A plug-in that takes longer to give or take its settings is logged.
const SLOW: Duration = Duration::from_secs(1);

/// The song's settings for a slot.
#[derive(Debug, Clone, PartialEq)]
struct Settings {
    state: Option<StateBlobId>,
    params: BTreeMap<ParamId, f64>,
}

impl Settings {
    fn of(doc: &Document, slot: PluginInstanceId) -> Option<Settings> {
        doc.plugin_slot(slot).map(|s| Settings {
            state: s.state,
            params: s.params.iter().map(|(p, v)| (*p, *v)).collect(),
        })
    }
}

/// `preset` is what `plugin` plays with `settings`.
#[derive(Debug, Clone)]
struct Entry {
    plugin: PluginRef,
    settings: Settings,
    preset: CurrentPreset,
}

/// The presets one slot showed.
#[derive(Debug, Default)]
struct Shown {
    /// Newest first.
    entries: Vec<Entry>,
    /// The song's state at the last timer step; none before the first.
    seen: Option<Option<StateBlobId>>,
    /// Since then the plug-in said that it changed something the song does
    /// not have (not a parameter).
    dirty: bool,
}

/// What a session knows about presets.
#[derive(Debug, Default)]
pub(super) struct Presets {
    shown: BTreeMap<PluginInstanceId, Shown>,
    /// The user's presets as last listed, by plug-in.
    lists: BTreeMap<(PluginFormat, String), PresetList>,
}

fn key(plugin: &PluginRef) -> (PluginFormat, String) {
    (plugin.format, plugin.id.clone())
}

fn same_plugin(a: &PluginRef, b: &PluginRef) -> bool {
    (a.format, &a.id) == (b.format, &b.id)
}

impl Presets {
    /// `slot` with `settings` shows `preset`.
    fn put(
        &mut self,
        slot: PluginInstanceId,
        plugin: &PluginRef,
        settings: Settings,
        preset: CurrentPreset,
    ) {
        let shown = self.shown.entry(slot).or_default();
        shown.entries.retain(|e| e.settings != settings);
        shown.entries.insert(
            0,
            Entry {
                plugin: plugin.clone(),
                settings,
                preset,
            },
        );
        shown.entries.truncate(MAX_SHOWN);
        shown.seen = None;
        shown.dirty = false;
    }

    /// [`Presets::put`] for the settings `doc` has now.
    fn put_now(&mut self, doc: &Document, slot: PluginInstanceId, preset: CurrentPreset) {
        if let (Some(s), Some(now)) = (doc.plugin_slot(slot), Settings::of(doc, slot)) {
            self.put(slot, &s.plugin, now, preset);
        }
    }

    /// The preset remembered for what `doc` has in `slot`.
    fn get(&self, doc: &Document, slot: PluginInstanceId) -> Option<&CurrentPreset> {
        let shown = self.shown.get(&slot)?;
        let plugin = &doc.plugin_slot(slot)?.plugin;
        let now = Settings::of(doc, slot)?;
        if shown.dirty && shown.seen == Some(now.state) {
            return None;
        }
        let mut entries = shown.entries.iter();
        entries
            .find(|e| e.settings == now && same_plugin(&e.plugin, plugin))
            .map(|e| &e.preset)
    }

    /// After a timer step: the plug-ins in `dirty` changed something the
    /// song does not have. Not one that was just given a state: many say so
    /// because of it.
    pub(super) fn note_dirty(&mut self, doc: &Document, dirty: &[PluginInstanceId]) {
        for (slot, shown) in &mut self.shown {
            let now = doc.plugin_slot(*slot).map(|s| s.state);
            if shown.seen != now {
                shown.seen = now;
                shown.dirty = false;
            } else if dirty.contains(slot) {
                shown.dirty = true;
            }
        }
    }

    /// The user's preset `name` of `plugin` is called `to` now; none: it is
    /// forgotten.
    fn rename_own(&mut self, plugin: &PluginRef, name: &PresetName, to: Option<&PresetName>) {
        let key = name.key();
        for shown in self.shown.values_mut() {
            shown.entries.retain_mut(|e| {
                let it = e.preset.from == PresetFrom::Yours
                    && same_plugin(&e.plugin, plugin)
                    && e.preset.name.to_lowercase() == key;
                if let (true, Some(to)) = (it, to) {
                    to.as_str().clone_into(&mut e.preset.name);
                }
                !it || to.is_some()
            });
        }
    }
}

impl Inner {
    /// The automated and riding parameters of `slot`: their values move
    /// without the user changing the sound.
    fn riding_of(&self, slot: PluginInstanceId) -> BTreeSet<ParamId> {
        slot_params(&self.riding_params(), slot)
    }
}

/// The preset work of one action, to run off the main thread.
#[derive(Debug)]
#[must_use = "run it on a worker, then give the result to Session::preset_finish"]
pub struct PresetWork {
    slot: PluginInstanceId,
    plugin: PluginRef,
    store: PresetStore,
    ask: Ask,
}

#[derive(Debug)]
enum Ask {
    List,
    /// No files: the plug-in's own.
    Factory(String),
    Load(PresetName, Option<FileMark>),
    Save {
        file: PresetFile,
        replace: Option<FileMark>,
        /// The song's settings when the sound was read.
        settings: Settings,
    },
    Rename(PresetName, PresetName, FileMark),
    Delete(PresetName, FileMark),
}

/// What [`PresetWork::run`] did, for [`Session::preset_finish`].
#[derive(Debug)]
#[must_use = "give it to Session::preset_finish"]
pub struct PresetDone {
    slot: PluginInstanceId,
    plugin: PluginRef,
    /// The files, listed after the work.
    list: Option<PresetList>,
    did: Did,
}

#[derive(Debug)]
enum Did {
    List,
    Factory(String),
    Load(PresetName, Result<PresetFile, StoreError>),
    Save(PresetName, Settings, Result<(), StoreError>),
    Rename(PresetName, PresetName, Result<(), StoreError>),
    Delete(PresetName, Result<(), StoreError>),
}

impl PresetWork {
    /// Reads or writes the files. It may take a while, and waits up to 10
    /// seconds for another running copy: never on the main thread.
    pub fn run(self) -> PresetDone {
        let (store, plugin) = (&self.store, &self.plugin);
        let did = match self.ask {
            Ask::List => Did::List,
            Ask::Factory(name) => Did::Factory(name),
            Ask::Load(name, mark) => {
                let r = store.load(plugin, &name, mark).map(|(file, _)| file);
                let r = r.map_err(|e| match e {
                    StoreError::Gone => why_gone(store, plugin, &name),
                    e => e,
                });
                Did::Load(name, r)
            }
            Ask::Save {
                file,
                replace,
                settings,
            } => {
                let r = store.save(&file, replace).map(drop);
                Did::Save(file.name, settings, r)
            }
            Ask::Rename(from, to, mark) => {
                let r = store.rename(plugin, &from, &to, mark);
                Did::Rename(from, to, r)
            }
            Ask::Delete(name, mark) => {
                let r = store.delete(plugin, &name, mark);
                Did::Delete(name, r)
            }
        };
        let list = (!matches!(did, Did::Factory(_))).then(|| store.list(plugin));
        PresetDone {
            slot: self.slot,
            plugin: self.plugin,
            list,
            did,
        }
    }

    /// Work on `slot` that touches no file, for a session that is scripted.
    pub fn scripted(slot: u64) -> PresetWork {
        PresetWork {
            slot: PluginInstanceId(slot),
            plugin: builtin::looper::looper_ref(),
            store: PresetStore::new(Default::default(), None),
            ask: Ask::Factory(String::new()),
        }
    }
}

impl PresetDone {
    /// The slot it is for.
    pub fn slot(&self) -> u64 {
        self.slot.0
    }
}

/// Presets (main thread, but for [`PresetWork::run`]).
impl Session {
    /// The presets for slot `slot`, and the one it shows. It reads no
    /// files: the user's are those of the last [`Session::preset_list`], or
    /// of any other finished preset work on the same plug-in.
    pub fn plugin_presets(&self, slot: u64) -> Result<PluginPresetsRow, VizError> {
        ffi_guard(|| {
            not_nested()?;
            let inner = self.lock_inner();
            let id = PluginInstanceId(slot);
            let Some(plugin) = inner.doc().plugin_slot(id).map(|s| s.plugin.clone()) else {
                return Ok(PluginPresetsRow::default());
            };
            if is_looper(&plugin) {
                return Ok(PluginPresetsRow::default());
            }
            let list = inner.presets.lists.get(&key(&plugin));
            Ok(PluginPresetsRow {
                factory: factory_names(&plugin),
                yours: list.map_or_else(Vec::new, |l| {
                    let rows = l.presets.iter().map(|h| OwnPresetRow {
                        name: h.name.as_str().to_owned(),
                        mark: h.mark.to_hex(),
                    });
                    rows.collect()
                }),
                unreadable: list.map_or(0, |l| l.unreadable),
                more: list.is_some_and(|l| l.more),
                current: self.shown_preset(&inner, id)?,
                off_reason: self.not_running(&plugin, id)?,
                offered: true,
            })
        })
    }

    /// Lists the user's presets for slot `slot` again.
    pub fn preset_list(&self, slot: u64) -> Result<PresetWork, VizError> {
        ffi_guard(|| self.preset_work(&self.lock_inner(), slot, Ask::List))
    }

    /// Loads preset `name` into slot `slot`: the factory one or the user's;
    /// without `from`, the factory one if there is one. `mark` is that of
    /// the row that was picked, for when two have the name.
    pub fn preset_load(
        &self,
        slot: u64,
        name: String,
        from: Option<PresetFrom>,
        mark: Option<String>,
    ) -> Result<PresetWork, VizError> {
        ffi_guard(|| {
            let inner = self.lock_inner();
            let (id, plugin) = preset_slot(&inner, slot)?;
            if let Some(why) = self.not_running(&plugin, id)? {
                return Err(bad(why));
            }
            let factory = factory_name(&plugin, &name);
            let ask = match (from, factory) {
                (Some(PresetFrom::Factory) | None, Some(factory)) => Ask::Factory(factory),
                (Some(PresetFrom::Factory), None) => return Err(gone(&plugin, &name)),
                (Some(PresetFrom::Yours) | None, _) => {
                    let name = PresetName::new(&name).map_err(|_| gone(&plugin, &name))?;
                    Ask::Load(name, mark.as_deref().map(mark_of).transpose()?)
                }
            };
            self.preset_work(&inner, slot, ask)
        })
    }

    /// Saves the sound slot `slot` has now as the user's preset `name`.
    /// `replace` is the mark of the preset of this name that the user said
    /// yes to replacing; without it a name that is taken is refused.
    pub fn preset_save(
        &self,
        slot: u64,
        name: String,
        replace: Option<String>,
    ) -> Result<PresetWork, VizError> {
        ffi_guard(|| {
            not_nested()?;
            let mut inner = self.lock_inner();
            let (id, plugin) = preset_slot(&inner, slot)?;
            let name = new_name(&plugin, &name)?;
            let replace = replace.as_deref().map(mark_of).transpose()?;
            if let Some(why) = self.not_running(&plugin, id)? {
                return Err(bad(why));
            }
            no_open_edit(&inner)?;
            self.land_newest(&mut inner, None)?;
            let riding = inner.riding_of(id);
            let history = &inner.history;
            let sound = timed(&plugin, "giving its settings", || {
                plugins::with(self.id, |p| {
                    p.map(|p| match p.refuses_the_song(history, id) {
                        true => Err(None),
                        false => p.read_sound(history.doc(), id, &riding).map_err(Some),
                    })
                })
            })?;
            let sound = sound
                .unwrap_or(Err(Some(SoundError::NotRunning)))
                .map_err(|e| match e {
                    Some(e) => sound_error(e, &plugin, &name),
                    None => bad(format!(
                        "{} did not take the settings this song has for it, so its sound cannot be saved as a preset.",
                        plugin.name
                    )),
                })?;
            let settings = Settings::of(inner.doc(), id).ok_or_else(|| slot_gone(&name))?;
            let file = PresetFile {
                name,
                plugin,
                state: sound.state,
                params: sound.params,
            };
            let ask = Ask::Save {
                file,
                replace,
                settings,
            };
            self.preset_work(&inner, slot, ask)
        })
    }

    /// Renames the user's preset `name` with this mark, of the plug-in in
    /// slot `slot`.
    pub fn preset_rename(
        &self,
        slot: u64,
        name: String,
        to: String,
        mark: String,
    ) -> Result<PresetWork, VizError> {
        ffi_guard(|| {
            let inner = self.lock_inner();
            let (_, plugin) = preset_slot(&inner, slot)?;
            let from = PresetName::new(&name).map_err(|_| gone(&plugin, &name))?;
            let ask = Ask::Rename(from, new_name(&plugin, &to)?, mark_of(&mark)?);
            self.preset_work(&inner, slot, ask)
        })
    }

    /// Moves the user's preset `name` with this mark, of the plug-in in
    /// slot `slot`, to the Trash.
    pub fn preset_delete(
        &self,
        slot: u64,
        name: String,
        mark: String,
    ) -> Result<PresetWork, VizError> {
        ffi_guard(|| {
            let inner = self.lock_inner();
            let (_, plugin) = preset_slot(&inner, slot)?;
            let name = PresetName::new(&name).map_err(|_| gone(&plugin, &name))?;
            self.preset_work(&inner, slot, Ask::Delete(name, mark_of(&mark)?))
        })
    }

    /// Takes the result of preset work into the song: a load becomes one
    /// undo step, "Load Preset". An error is the sentence for the user; the
    /// list is up to date also then.
    pub fn preset_finish(&self, done: PresetDone) -> Result<DocSnapshot, VizError> {
        ffi_guard(|| {
            not_nested()?;
            let mut inner = self.lock_inner();
            let PresetDone {
                slot,
                plugin,
                list,
                did,
            } = done;
            if let Some(list) = list {
                inner.presets.lists.insert(key(&plugin), list);
            }
            let failed = |e, name, saving| store_error(e, &plugin, name, saving);
            match did {
                Did::List => {}
                Did::Factory(name) => {
                    drop(inner);
                    return self.load_factory(slot, &plugin, name);
                }
                Did::Load(name, r) => {
                    let file = r.map_err(|e| failed(e, &name, false))?;
                    return self.load_own(&mut inner, slot, file);
                }
                Did::Save(name, settings, r) => {
                    r.map_err(|e| failed(e, &name, true))?;
                    // What had the name is another sound, or was gone.
                    inner.presets.rename_own(&plugin, &name, None);
                    let preset = yours(&name);
                    inner.presets.put(slot, &plugin, settings, preset);
                }
                Did::Rename(name, to, r) => {
                    let said = match r {
                        Err(StoreError::Taken(_)) => &to,
                        _ => &name,
                    };
                    r.map_err(|e| failed(e, said, false))?;
                    inner.presets.rename_own(&plugin, &name, Some(&to));
                }
                Did::Delete(name, r) => {
                    r.map_err(|e| failed(e, &name, false))?;
                    let list = inner.presets.lists.get(&key(&plugin));
                    // Two may have had the name.
                    if !list.is_some_and(|l| l.presets.iter().any(|h| h.name.key() == name.key())) {
                        inner.presets.rename_own(&plugin, &name, None);
                    }
                }
            }
            inner.snapshot()
        })
    }

    fn preset_work(&self, inner: &Inner, slot: u64, ask: Ask) -> Result<PresetWork, VizError> {
        let (slot, plugin) = preset_slot(inner, slot)?;
        let trash = crate::retention::trash_dir(inner.trash_dir.as_deref());
        Ok(PresetWork {
            slot,
            plugin,
            store: PresetStore::new(recovery::support_dir().join("Presets"), trash),
            ask,
        })
    }

    /// A factory preset: every value of it, as one step in the song.
    fn load_factory(
        &self,
        slot: PluginInstanceId,
        plugin: &PluginRef,
        name: String,
    ) -> Result<DocSnapshot, VizError> {
        {
            let mut inner = self.lock_inner();
            still_there(&inner, slot, plugin).ok_or_else(|| slot_gone_text(&name))?;
            no_open_edit(&inner)?;
            self.land_newest(&mut inner, None)?;
        }
        let args = [
            ("slot".to_owned(), ArgValue::Int(slot.0 as i64)),
            ("preset".to_owned(), ArgValue::Text(name.clone())),
        ];
        let snapshot = self.run_mixer_edit("mixer.load_preset", LOAD_LABEL, &args)?;
        let mut inner = self.lock_inner();
        let Inner {
            presets, history, ..
        } = &mut *inner;
        let from = PresetFrom::Factory;
        presets.put_now(history.doc(), slot, CurrentPreset { from, name });
        Ok(snapshot)
    }

    /// A preset of the user's: the plug-in takes it first, then the song.
    fn load_own(
        &self,
        inner: &mut Inner,
        slot: PluginInstanceId,
        file: PresetFile,
    ) -> Result<DocSnapshot, VizError> {
        let name = &file.name;
        let plugin = still_there(inner, slot, &file.plugin).ok_or_else(|| slot_gone(name))?;
        if let Some(why) = self.not_running(&plugin, slot)? {
            return Err(bad(why));
        }
        no_open_edit(inner)?;
        self.land_newest(inner, None)?;
        // The host no longer knows of a change it reported: one that could
        // not become its step yet would be lost in this one.
        if inner.held_own.contains(&slot) || inner.held.iter().any(|g| g.slot == slot) {
            return Err(sound_error(SoundError::Busy, &plugin, name));
        }
        let was = self.shown_preset(inner, slot)?;
        let riding = inner.riding_of(slot);
        let sound = Sound {
            state: file.state.clone(),
            params: file.params.clone(),
        };
        // It is on disk before the plug-in is called.
        inner.mark_with(self.id, false, Some(&plugin));
        recovery::before_sync();
        // Only the steps this load drops count.
        inner.history.take_dropped_for_size();
        let history = &mut inner.history;
        let loaded = timed(&plugin, "taking a preset", || {
            plugins::with(self.id, |p| {
                p.map(|p| p.load_sound(history, slot, &sound, &riding, LOAD_LABEL))
            })
        });
        self.mark(inner);
        let changed = match loaded?.unwrap_or(Err(SoundError::NotRunning)) {
            Ok(changed) => changed,
            Err(e) => {
                if let SoundError::Restarted(_) = &e {
                    // The song has the old sound now, for the fresh instance.
                    inner.version += 1;
                    inner.news.doc_changed = true;
                    inner.news.slots_changed = true;
                    if let Some(was) = was {
                        inner.presets.put_now(inner.history.doc(), slot, was);
                    }
                    inner.reload_host(self.id);
                    self.mark(inner);
                }
                return Err(sound_error(e, &plugin, name));
            }
        };
        let mut notes = Vec::new();
        if changed {
            match inner.history.take_dropped_for_size() {
                0 => {}
                1 => {
                    notes.push("This preset is large: the oldest undo step was dropped.".to_owned())
                }
                n => notes.push(format!(
                    "This preset is large: the {n} oldest undo steps were dropped."
                )),
            }
            // The old sound went into the song without a step: what Undo
            // comes back to. In a group Undo goes further back.
            if !inner.history.acting() && !inner.history.in_group() {
                let Inner {
                    presets, history, ..
                } = &mut *inner;
                if let (Some(was), Some(before)) = (was, history.peek_undo()) {
                    presets.put_now(before, slot, was);
                }
            }
            inner.version += 1;
            inner.news.params_changed.insert(slot.0);
            inner.reload_host(self.id);
            self.mark(inner);
        }
        inner
            .presets
            .put_now(inner.history.doc(), slot, yours(name));
        // The new state has the automated parameters somewhere else.
        self.sync_loaded_plugins(inner, &[slot]);
        inner.snapshot_with(notes)
    }

    /// The composer's newest changes become their steps: a gesture that
    /// ended and a plug-in's own change still waiting. They are theirs, so
    /// they land with Co-Producer not acting; and what Co-Producer is about
    /// to do was approved for the song before them (`approved`: its version
    /// and step; none: as it is now), so it is then refused.
    pub(super) fn land_newest(
        &self,
        inner: &mut Inner,
        approved: Option<(u64, u64)>,
    ) -> Result<(), VizError> {
        let was = approved.unwrap_or((inner.version, inner.history.present_serial()));
        let acting = inner.history.acting();
        if acting {
            inner.set_acting(false);
        }
        if self.pump(inner) {
            inner.news.doc_changed = true;
        }
        let _ = self.adopt_quiet_own(inner);
        if acting {
            inner.sync_acting();
            if (inner.version, inner.history.present_serial()) != was {
                return Err(bad(CHANGED));
            }
        }
        Ok(())
    }

    /// Why `slot` has no presets to work with now: it is not running.
    fn not_running(
        &self,
        plugin: &PluginRef,
        slot: PluginInstanceId,
    ) -> Result<Option<String>, VizError> {
        let state = plugins::with(self.id, |p| p.and_then(|p| p.state(slot)))?;
        Ok(match state {
            Some(SlotState::Live) => None,
            Some(SlotState::Loading) => Some(format!("{} is still loading.", plugin.name)),
            Some(SlotState::Failed(why)) => Some(format!("{} is not running: {why}.", plugin.name)),
            None => Some(format!("{} is not running.", plugin.name)),
        })
    }

    /// The preset `slot` shows: the one remembered for the song's settings,
    /// while the plug-in holds nothing else; for a built-in without one, the
    /// factory preset its values match.
    fn shown_preset(
        &self,
        inner: &Inner,
        slot: PluginInstanceId,
    ) -> Result<Option<CurrentPreset>, VizError> {
        let doc = inner.doc();
        let builtin = doc
            .plugin_slot(slot)
            .is_some_and(|s| s.plugin.format == PluginFormat::Builtin);
        let remembered = inner.presets.get(doc, slot);
        plugins::with(self.id, |p| {
            let p = p?;
            if remembered.is_some() && !inner.held_own.contains(&slot) {
                let mut moving = automated_params(doc, slot);
                moving.extend(inner.riding_of(slot));
                let unstored = p.uncommitted(slot);
                if unstored.iter().all(|(param, _)| moving.contains(param))
                    && !p.pending_own_changes().contains(&slot)
                {
                    return remembered.cloned();
                }
            }
            let own = p.presets(slot).filter(|_| builtin)?;
            let name = own.names.get(own.current?)?.clone();
            let from = PresetFrom::Factory;
            Some(CurrentPreset { from, name })
        })
    }

    /// The presets slots show now, before plug-in settings are stored in
    /// the song without a change by the user ([`Session::keep_shown`]).
    pub(super) fn all_shown(&self, inner: &Inner) -> Vec<(PluginInstanceId, CurrentPreset)> {
        let slots = inner.presets.shown.keys();
        slots
            .filter_map(|s| Some((*s, self.shown_preset(inner, *s).ok()??)))
            .collect()
    }

    /// The presets `shown` ([`Session::all_shown`]) are what the settings
    /// stored since hold too, though their bytes may be others.
    pub(super) fn keep_shown(inner: &mut Inner, shown: Vec<(PluginInstanceId, CurrentPreset)>) {
        let Inner {
            presets, history, ..
        } = inner;
        for (slot, preset) in shown {
            presets.put_now(history.doc(), slot, preset);
        }
    }
}

/// The store finds a preset by the name in its file. One listed before may
/// be a file since then that says no name: a newer VizDAW wrote it, or it
/// was damaged.
fn why_gone(store: &PresetStore, plugin: &PluginRef, name: &PresetName) -> StoreError {
    let Ok(folder) = store.folder(Some(plugin)) else {
        return StoreError::Gone;
    };
    let file = folder.join(format!("{}.vizpreset", file_stem(name)));
    match read_header(&file, plugin) {
        Err(e @ (FileError::Newer | FileError::Damaged | FileError::NotAPreset)) => e.into(),
        _ => StoreError::Gone,
    }
}

/// Runs `f`, which calls `plugin`; a slow one is logged by name.
fn timed<T>(plugin: &PluginRef, what: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    let took = start.elapsed();
    if took > SLOW {
        core_fsafe::app_log!("{}: {what} took {:.1} s", plugin.name, took.as_secs_f64());
    }
    out
}

/// `Busy` inside a plug-in's own call, before a lock that call may hold.
fn not_nested() -> Result<(), VizError> {
    if plugins::is_busy() {
        return Err(VizError::Busy {
            message: "plugin host is busy".into(),
        });
    }
    Ok(())
}

fn no_open_edit(inner: &Inner) -> Result<(), VizError> {
    if inner.edit_label.is_some() || inner.history.in_transaction() {
        return Err(edit_open_busy());
    }
    Ok(())
}

/// Slot `slot` and its plug-in, when it can have presets.
fn preset_slot(inner: &Inner, slot: u64) -> Result<(PluginInstanceId, PluginRef), VizError> {
    let id = PluginInstanceId(slot);
    let plugin = inner.doc().plugin_slot(id).map(|s| s.plugin.clone());
    match plugin {
        None => Err(bad(format!("This song has no slot {slot}."))),
        Some(p) if is_looper(&p) => Err(bad(format!("{} has no presets.", p.name))),
        Some(p) => Ok((id, p)),
    }
}

/// The plug-in of `slot`, when it is still `plugin`.
fn still_there(inner: &Inner, slot: PluginInstanceId, plugin: &PluginRef) -> Option<PluginRef> {
    let now = &inner.doc().plugin_slot(slot)?.plugin;
    same_plugin(now, plugin).then(|| now.clone())
}

fn factory_names(plugin: &PluginRef) -> Vec<String> {
    match plugin.format {
        PluginFormat::Builtin => builtin::preset_names(&plugin.id),
        _ => Vec::new(),
    }
}

/// The factory preset that `name` calls, as a command finds it.
fn factory_name(plugin: &PluginRef, name: &str) -> Option<String> {
    let fold = |s: &str| s.trim().replace('\u{2212}', "-").to_lowercase();
    let mut names = factory_names(plugin).into_iter();
    names.find(|n| fold(n) == fold(name))
}

/// `text` as the name of a new preset of `plugin`.
fn new_name(plugin: &PluginRef, text: &str) -> Result<PresetName, VizError> {
    let name = PresetName::new(text).map_err(|e| {
        bad(match e {
            NameError::Empty => "Give the preset a name.",
            NameError::TooLong => "The name of a preset has at most 100 characters.",
            NameError::BadCharacter => {
                "The name has a character that cannot be seen. Type it again."
            }
        })
    })?;
    match factory_name(plugin, name.as_str()) {
        Some(n) => Err(bad(format!(
            "\"{n}\" is a factory preset. Choose another name."
        ))),
        None => Ok(name),
    }
}

fn mark_of(text: &str) -> Result<FileMark, VizError> {
    FileMark::from_hex(text).ok_or_else(|| bad("The mark of a preset is 64 hexadecimal digits."))
}

fn yours(name: &PresetName) -> CurrentPreset {
    CurrentPreset {
        from: PresetFrom::Yours,
        name: name.as_str().to_owned(),
    }
}

fn bad(message: impl Into<String>) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

fn gone(plugin: &PluginRef, name: &str) -> VizError {
    bad(format!("{} has no preset \"{name}\".", plugin.name))
}

fn slot_gone(name: &PresetName) -> VizError {
    slot_gone_text(name.as_str())
}

fn slot_gone_text(name: &str) -> VizError {
    bad(format!(
        "The plug-in the preset \"{name}\" was for is gone. Nothing was changed."
    ))
}

/// `e` for the user; the plug-in's own words go to the log.
fn sound_error(e: SoundError, plugin: &PluginRef, preset: &PresetName) -> VizError {
    core_fsafe::app_log!("{}, preset: {e}", plugin.name);
    let (plugin, preset) = (&plugin.name, preset.as_str());
    bad(match e {
        SoundError::NotRunning => format!("{plugin} is not running."),
        SoundError::Busy => {
            return VizError::Busy {
                message: format!(
                    "{plugin} is still being changed. Let go of its controls and try again."
                ),
            };
        }
        SoundError::NoSettings(_) => {
            format!("{plugin} cannot give its settings, so presets do not work with it.")
        }
        SoundError::Refused(_) => {
            format!("{plugin} refused the preset \"{preset}\". Its sound is as it was.")
        }
        SoundError::Restarted(_) => format!(
            "{plugin} refused the preset \"{preset}\" and was restarted with the sound it had."
        ),
        SoundError::Document(why) => format!(
            "The song could not take the preset \"{preset}\" ({why}). The sound of {plugin} is as it was."
        ),
    })
}

/// `e` for the user. `saving`: it is about the sound that was to be saved.
fn store_error(e: StoreError, plugin: &PluginRef, preset: &PresetName, saving: bool) -> VizError {
    let (plugin_name, name) = (&plugin.name, preset.as_str());
    let message = match e {
        StoreError::Taken(_) => {
            format!("You already have a {plugin_name} preset named \"{name}\".")
        }
        StoreError::Changed => format!(
            "The preset \"{name}\" is not the one you saw: it was changed. Nothing was changed now."
        ),
        StoreError::Gone | StoreError::File(FileError::Missing) => return gone(plugin, name),
        StoreError::Trash(why) => {
            return VizError::Io {
                message: format!(
                    "The preset \"{name}\" could not go to the Trash ({why}). Nothing was changed."
                ),
            };
        }
        StoreError::InTrash(why) => {
            return VizError::Io {
                message: format!(
                    "The preset \"{name}\" could not be saved ({why}). The old one is in the Trash."
                ),
            };
        }
        StoreError::File(FileError::Io(why)) => {
            return VizError::Io {
                message: format!(
                    "The preset \"{name}\" could not be read or written ({why}). Nothing was changed."
                ),
            };
        }
        StoreError::File(FileError::TooLarge) if saving => {
            format!("The settings of {plugin_name} are too large for a preset.")
        }
        StoreError::File(_) if saving => {
            format!("The settings of {plugin_name} cannot be kept in a preset.")
        }
        StoreError::File(FileError::TooLarge) => {
            format!("The preset \"{name}\" is too large. Nothing was changed.")
        }
        StoreError::File(FileError::Newer) => {
            format!("The preset \"{name}\" was made by a newer VizDAW. Nothing was changed.")
        }
        StoreError::File(FileError::Damaged | FileError::NotAPreset | FileError::OtherPlugin) => {
            format!("The preset \"{name}\" is damaged. Nothing was changed.")
        }
    };
    bad(message)
}
