//! Presets in a song: the factory ones and the user's own (session tools
//! design §4).
//!
//! A file may be slow, and another running copy may hold the presets for
//! seconds, so nothing here touches one on the main thread. Every action
//! has three parts:
//!
//! 1. `preset_list`, `preset_load`, `preset_save`, `preset_rename` or
//!    `preset_delete` (main thread) checks what can be checked at once,
//!    reads the sound to save and stores it in the song (no undo step), and
//!    gives a [`PresetWork`];
//! 2. [`PresetWork::run`] (a worker) reads or writes the files and lists
//!    them again;
//! 3. [`Session::preset_finish`] (main thread) takes the result into the
//!    song. The slot may be gone by then, or hold another plug-in: it looks
//!    again.
//!
//! Which preset a slot shows is remembered beside the song's settings for
//! the slot, so it comes back with Undo and goes with any change. It is not
//! in the song.

pub(crate) mod commands;

use super::{Inner, Session, edit_open_busy};
use crate::co_producer::CHANGED;
use crate::error::VizError;
use crate::guard::ffi_guard;
use crate::plugins;
use crate::presets::{
    FileError, FileMark, PresetFile, PresetList, PresetName, PresetStore, StoreError,
    factory_called, file_stem, new_preset_name, read_header,
};
use crate::recovery;
use crate::snapshot::{CurrentPreset, DocSnapshot, OwnPresetRow, PluginPresetsRow, PresetFrom};
use core_control::registry::ArgValue;
use core_host::builtin;
use core_host::{PluginHost, SlotState, Sound, SoundError};
use core_model::automation::{automated_params, slot_params};
use core_model::diff::{ChangeItem, preset_load_item, shown_name};
use core_model::document::Document;
use core_model::ids::{PluginInstanceId, StateBlobId};
use core_model::looper::is_looper;
use core_model::mixer::{ParamId, PluginFormat, PluginRef};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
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

/// A preset, and the mark of its file when it is the user's.
#[derive(Debug, Clone)]
struct Named {
    preset: CurrentPreset,
    mark: Option<FileMark>,
}

impl Named {
    fn factory(name: String) -> Named {
        let from = PresetFrom::Factory;
        Named {
            preset: CurrentPreset { from, name },
            mark: None,
        }
    }

    fn yours(name: &PresetName, mark: FileMark) -> Named {
        Named {
            preset: CurrentPreset {
                from: PresetFrom::Yours,
                name: name.as_str().to_owned(),
            },
            mark: Some(mark),
        }
    }

    /// Whether it is the user's preset `name`, whatever file it was.
    fn is_yours(&self, name: &PresetName) -> bool {
        self.mark.is_some() && self.preset.name.to_lowercase() == name.key()
    }
}

/// `named` is what `plugin` plays with `settings`.
#[derive(Debug, Clone)]
struct Entry {
    plugin: PluginRef,
    settings: Settings,
    named: Named,
}

/// A save under way: the song has the sound that is saved.
#[derive(Debug)]
struct Saving {
    id: u64,
    /// The song's settings with that sound. More than one when it was
    /// stored again since, in other bytes.
    settings: Vec<Settings>,
}

/// What a slot showed before its settings are stored in the song again.
#[derive(Debug)]
pub(super) struct Showed {
    pub(super) slot: PluginInstanceId,
    named: Option<Named>,
    /// The song's settings, when the plug-in had nothing else.
    settings: Option<Settings>,
}

/// The presets one slot showed.
#[derive(Debug, Default)]
struct Shown {
    /// Newest first.
    entries: Vec<Entry>,
    /// Oldest first.
    saving: Vec<Saving>,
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
    /// The user's presets as last listed, by plug-in, and when that was
    /// ([`next_number`]).
    lists: BTreeMap<(PluginFormat, String), (u64, PresetList)>,
}

/// Numbers that only grow: a list begun after another one has the greater.
fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn key(plugin: &PluginRef) -> (PluginFormat, String) {
    (plugin.format, plugin.id.clone())
}

fn same_plugin(a: &PluginRef, b: &PluginRef) -> bool {
    (a.format, &a.id) == (b.format, &b.id)
}

impl Presets {
    /// `slot` with `settings` shows `named`.
    fn put(
        &mut self,
        slot: PluginInstanceId,
        plugin: &PluginRef,
        settings: Settings,
        named: Named,
    ) {
        let entries = &mut self.shown.entry(slot).or_default().entries;
        entries.retain(|e| e.settings != settings);
        entries.insert(
            0,
            Entry {
                plugin: plugin.clone(),
                settings,
                named,
            },
        );
        entries.truncate(MAX_SHOWN);
    }

    /// [`Presets::put`] for the settings `doc` has.
    fn put_in(&mut self, doc: &Document, slot: PluginInstanceId, named: Named) {
        if let (Some(s), Some(now)) = (doc.plugin_slot(slot), Settings::of(doc, slot)) {
            self.put(slot, &s.plugin, now, named);
        }
    }

    /// The plug-in was given what `doc` has for `slot`, which is `named`.
    /// Many then say that something changed.
    fn given(&mut self, doc: &Document, slot: PluginInstanceId, named: Named) {
        self.put_in(doc, slot, named);
        if let Some(shown) = self.shown.get_mut(&slot) {
            shown.seen = None;
            shown.dirty = false;
        }
    }

    /// The plug-in's sound was stored in `doc`: what it says from now on is
    /// a change.
    fn stored(&mut self, doc: &Document, slot: PluginInstanceId) {
        let shown = self.shown.entry(slot).or_default();
        shown.seen = doc.plugin_slot(slot).map(|s| s.state);
        shown.dirty = false;
    }

    /// A save of the sound that `doc` has for `slot` begins.
    fn save_begins(&mut self, doc: &Document, slot: PluginInstanceId, id: u64) {
        let saving = &mut self.shown.entry(slot).or_default().saving;
        // One whose result never came.
        if saving.len() >= MAX_SHOWN {
            saving.remove(0);
        }
        let settings = Settings::of(doc, slot).into_iter().collect();
        saving.push(Saving { id, settings });
    }

    /// Save `id` is over: the settings of the song that have the sound.
    fn save_ends(&mut self, slot: PluginInstanceId, id: u64) -> Vec<Settings> {
        let Some(shown) = self.shown.get_mut(&slot) else {
            return Vec::new();
        };
        match shown.saving.iter().position(|s| s.id == id) {
            Some(at) => shown.saving.remove(at).settings,
            None => Vec::new(),
        }
    }

    /// Whether the plug-in in `slot` said that it changed something `doc`
    /// does not have.
    fn is_dirty(&self, doc: &Document, slot: PluginInstanceId) -> bool {
        let now = doc.plugin_slot(slot).map(|s| s.state);
        let shown = self.shown.get(&slot);
        shown.is_some_and(|s| s.dirty && s.seen == now)
    }

    /// The preset remembered for what `doc` has in `slot`.
    fn get(&self, doc: &Document, slot: PluginInstanceId) -> Option<&Named> {
        let shown = self.shown.get(&slot)?;
        let plugin = &doc.plugin_slot(slot)?.plugin;
        let now = Settings::of(doc, slot)?;
        let mut entries = shown.entries.iter();
        entries
            .find(|e| e.settings == now && same_plugin(&e.plugin, plugin))
            .map(|e| &e.named)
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

    /// Keeps the entries of `plugin` that `keep` says yes to.
    fn retain(&mut self, plugin: &PluginRef, mut keep: impl FnMut(&mut Named) -> bool) {
        for shown in self.shown.values_mut() {
            let entries = &mut shown.entries;
            entries.retain_mut(|e| !same_plugin(&e.plugin, plugin) || keep(&mut e.named));
        }
    }

    /// Takes `list`, begun as number `at`, unless a newer one is here.
    fn take_list(&mut self, plugin: &PluginRef, at: u64, list: PresetList) {
        let had = self.lists.get(&key(plugin));
        if had.is_none_or(|(had, _)| *had < at) {
            self.lists.insert(key(plugin), (at, list));
        }
    }

    /// Forgets the presets of the user's that are not in the list, if it is
    /// whole: another song or another running copy changed them.
    fn drop_unlisted(&mut self, plugin: &PluginRef) {
        let Some((_, list)) = self.lists.get(&key(plugin)) else {
            return;
        };
        if list.more || list.unreadable > 0 {
            return;
        }
        let there: Vec<(FileMark, String)> = list
            .presets
            .iter()
            .map(|h| (h.mark, h.name.as_str().to_owned()))
            .collect();
        self.retain(plugin, |n| {
            let file =
                |(mark, name): &(FileMark, String)| Some(*mark) == n.mark && *name == n.preset.name;
            n.mark.is_none() || there.iter().any(file)
        });
    }
}

/// The slots of both songs whose settings are not the same.
pub(super) fn changed_slots(before: &Document, now: &Document) -> Vec<PluginInstanceId> {
    let slots = crate::mixer::slot_ids(now).into_iter();
    slots
        .filter(|s| before.plugin_slot(*s).is_some())
        .filter(|s| Settings::of(before, *s) != Settings::of(now, *s))
        .collect()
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
    /// Co-Producer's, from a preview: only the very file that was shown
    /// will do.
    shown: bool,
    /// Held while it may write.
    _writes: Option<commands::Underway>,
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
        /// Replace whatever has the name: a command said so.
        over: bool,
        /// What [`Presets`] knows it as.
        id: u64,
    },
    /// Without a mark: the only one of its name.
    Rename(PresetName, PresetName, Option<FileMark>),
    Delete(PresetName, Option<FileMark>),
}

/// What [`PresetWork::run`] did, for [`Session::preset_finish`].
#[derive(Debug)]
#[must_use = "give it to Session::preset_finish"]
pub struct PresetDone {
    slot: PluginInstanceId,
    plugin: PluginRef,
    /// The files, listed after the work, and when ([`next_number`]).
    list: Option<(u64, PresetList)>,
    did: Did,
    /// As [`PresetWork`] has it.
    shown: bool,
}

#[derive(Debug)]
enum Did {
    List,
    Factory(String),
    Load(PresetName, Result<(PresetFile, FileMark), StoreError>),
    Save(PresetName, u64, Result<FileMark, StoreError>),
    Rename(
        PresetName,
        PresetName,
        Option<FileMark>,
        Result<FileMark, StoreError>,
    ),
    Delete(PresetName, Option<FileMark>, Result<(), StoreError>),
}

impl Did {
    /// Why the store did not write, and the preset it says so of.
    fn error(&self) -> Option<(&PresetName, &StoreError)> {
        match self {
            Did::Rename(_, to, _, Err(e @ StoreError::Taken(_))) => Some((to, e)),
            Did::Save(name, _, Err(e))
            | Did::Rename(name, _, _, Err(e))
            | Did::Delete(name, _, Err(e)) => Some((name, e)),
            _ => None,
        }
    }

    /// A line in the log for a file that was not written: when the app is
    /// quitting, nobody takes the result any more.
    fn log_failure(&self, plugin: &PluginRef) {
        let (what, name, e) = match self {
            // No fault: the user is asked for another name.
            Did::Save(_, _, Err(StoreError::Taken(_)))
            | Did::Rename(_, _, _, Err(StoreError::Taken(_))) => return,
            Did::Save(name, _, Err(e)) => ("saved", name, e),
            Did::Rename(name, _, _, Err(e)) => ("renamed", name, e),
            Did::Delete(name, _, Err(e)) => ("deleted", name, e),
            _ => return,
        };
        let why = store_error(e.clone(), plugin, name, what == "saved");
        core_fsafe::app_log!("a preset was not {what}: {why}");
    }
}

impl PresetWork {
    /// Reads or writes the files. It may take a while, and waits up to 10
    /// seconds for another running copy: never on the main thread, but for
    /// Co-Producer's, which waits one second.
    pub fn run(self) -> PresetDone {
        let (store, plugin) = (&self.store, &self.plugin);
        let did = match self.ask {
            Ask::List => Did::List,
            Ask::Factory(name) => Did::Factory(name),
            Ask::Load(name, mark) => {
                let r = store.load(plugin, &name, mark).map_err(|e| match e {
                    StoreError::Gone => why_gone(store, plugin, &name),
                    e => e,
                });
                // The store gives a changed one too, when it is the only one.
                let r = match r {
                    Ok((_, now)) if self.shown && Some(now) != mark => Err(StoreError::Changed),
                    r => r,
                };
                Did::Load(name, r)
            }
            Ask::Save {
                file,
                replace,
                over,
                id,
            } => {
                let r = match store.save(&file, replace) {
                    Err(StoreError::Taken(mark)) if over => store.save(&file, Some(mark)),
                    r => r,
                };
                Did::Save(file.name, id, r)
            }
            Ask::Rename(from, to, mark) => {
                let r = marked(store, plugin, &from, mark);
                let mark = r.as_ref().ok().copied();
                let r = r.and_then(|m| store.rename(plugin, &from, &to, m));
                Did::Rename(from, to, mark, r)
            }
            Ask::Delete(name, mark) => {
                let r = marked(store, plugin, &name, mark);
                let mark = r.as_ref().ok().copied();
                let r = r.and_then(|m| store.delete(plugin, &name, m));
                Did::Delete(name, mark, r)
            }
        };
        did.log_failure(plugin);
        let list = (!matches!(did, Did::Factory(_))).then(|| (next_number(), store.list(plugin)));
        PresetDone {
            slot: self.slot,
            plugin: self.plugin,
            list,
            did,
            shown: self.shown,
        }
    }

    /// Whether [`PresetWork::run`] reads or writes any: a factory preset's
    /// does not, and is done at once on any thread.
    pub fn has_files(&self) -> bool {
        !matches!(self.ask, Ask::Factory(_))
    }

    /// Work on `slot` that touches no file, for a session that is scripted.
    pub fn scripted(slot: u64) -> PresetWork {
        PresetWork {
            slot: PluginInstanceId(slot),
            plugin: builtin::looper::looper_ref(),
            store: PresetStore::new(Default::default(), None),
            ask: Ask::Factory(String::new()),
            shown: false,
            _writes: None,
        }
    }
}

impl PresetDone {
    /// The slot it is for.
    pub fn slot(&self) -> u64 {
        self.slot.0
    }

    /// Whether it was refused because another file has the name than the one
    /// the user was asked about, or one has it that had none: nothing was
    /// changed, and the user is asked about that one.
    pub fn asks_again(&self) -> bool {
        let e = self.did.error().map(|(_, e)| e);
        matches!(e, Some(StoreError::Changed | StoreError::Taken(_)))
    }

    /// Why a file was not written, for when the song it is for is closed and
    /// [`Session::preset_finish`] cannot say it.
    pub fn failure(&self) -> Option<VizError> {
        let (name, e) = self.did.error()?;
        let saving = matches!(self.did, Did::Save(..));
        Some(store_error(e.clone(), &self.plugin, name, saving))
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
            let list = inner.presets.lists.get(&key(&plugin)).map(|(_, l)| l);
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
                current: self.shown_preset(&inner, id)?.map(|n| n.preset),
                off_reason: self.not_running(&plugin, id)?,
                offered: true,
            })
        })
    }

    /// Lists the user's presets for slot `slot` again.
    pub fn preset_list(&self, slot: u64) -> Result<PresetWork, VizError> {
        ffi_guard(|| {
            not_nested()?;
            self.preset_work(&self.lock_inner(), slot, Ask::List)
        })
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
            not_nested()?;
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

    /// Saves the sound slot `slot` has now as the user's preset `name`. The
    /// song has it too from now on, without a step. `Busy` while a control
    /// of the plug-in is held.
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
            let was = self.showed(&inner, id);
            let unchanged = self.unchanged_plugins(&inner);
            let riding = inner.riding_of(id);
            let had = Settings::of(inner.doc(), id);
            Self::log_so_far(&mut inner);
            let history = &mut inner.history;
            let sound = timed(&plugin, "giving its settings", || {
                plugins::with(self.id, |p| {
                    p.map(|p| match p.refuses_the_song(history, id) {
                        true => Err(None),
                        false => p.store_sound(history, id, &riding).map_err(Some),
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
            inner.stored(&unchanged);
            Self::keep_shown(&mut inner, was.into_iter().collect());
            // Storing it is no change of the song's sound.
            Self::log_instead(&mut inner, None);
            // The title shows Edited when the song did not have it.
            inner.news.doc_changed |= Settings::of(inner.doc(), id) != had;
            let number = next_number();
            let Inner {
                presets, history, ..
            } = &mut *inner;
            presets.stored(history.doc(), id);
            presets.save_begins(history.doc(), id, number);
            let file = PresetFile {
                name,
                plugin,
                state: sound.state,
                params: sound.params,
            };
            let ask = Ask::Save {
                file,
                replace,
                over: false,
                id: number,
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
            not_nested()?;
            let inner = self.lock_inner();
            let (_, plugin) = preset_slot(&inner, slot)?;
            let from = PresetName::new(&name).map_err(|_| gone(&plugin, &name))?;
            let ask = Ask::Rename(from, new_name(&plugin, &to)?, Some(mark_of(&mark)?));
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
            not_nested()?;
            let inner = self.lock_inner();
            let (_, plugin) = preset_slot(&inner, slot)?;
            let name = PresetName::new(&name).map_err(|_| gone(&plugin, &name))?;
            self.preset_work(&inner, slot, Ask::Delete(name, Some(mark_of(&mark)?)))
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
                shown,
            } = done;
            if let Some((at, list)) = list {
                inner.presets.take_list(&plugin, at, list);
            }
            if let Did::Factory(name) = did {
                still_open(&inner, &name)?;
                drop(inner);
                return self.load_factory(slot, &plugin, name);
            }
            let notes = self.take_did(&mut inner, slot, &plugin, did, shown);
            // Also what an older list than the one that is here has.
            inner.presets.drop_unlisted(&plugin);
            inner.snapshot_with(notes?)
        })
    }

    /// The result `did` of preset work but a factory load; returns what to
    /// tell the user.
    fn take_did(
        &self,
        inner: &mut Inner,
        slot: PluginInstanceId,
        plugin: &PluginRef,
        did: Did,
        shown: bool,
    ) -> Result<Vec<String>, VizError> {
        let failed = |e, name, saving| match e {
            StoreError::Changed | StoreError::Gone if shown => commands::changed(name),
            e => store_error(e, plugin, name, saving),
        };
        match did {
            Did::List | Did::Factory(_) => {}
            Did::Load(name, r) => {
                still_open(inner, name.as_str())?;
                let (file, mark) = r.map_err(|e| failed(e, &name, false))?;
                return self.load_own(inner, slot, file, mark);
            }
            Did::Save(name, id, r) => {
                let settings = inner.presets.save_ends(slot, id);
                let mark = r.map_err(|e| failed(e, &name, true))?;
                Self::log_file(inner, plugin, &name, "added".into());
                // What had the name is another sound, or was gone.
                inner.presets.retain(plugin, |n| !n.is_yours(&name));
                for s in settings {
                    inner
                        .presets
                        .put(slot, plugin, s, Named::yours(&name, mark));
                }
            }
            Did::Rename(name, to, mark, r) => {
                let said = match r {
                    Err(StoreError::Taken(_)) => &to,
                    _ => &name,
                };
                let new = r.map_err(|e| failed(e, said, false))?;
                let change = format!("renamed to \"{}\"", shown_name(to.as_str()));
                Self::log_file(inner, plugin, &name, change);
                inner.presets.retain(plugin, |n| {
                    if n.is_yours(&name) && n.mark == mark {
                        *n = Named::yours(&to, new);
                    }
                    true
                });
            }
            Did::Delete(name, mark, r) => {
                r.map_err(|e| failed(e, &name, false))?;
                Self::log_file(inner, plugin, &name, "deleted (to the Trash)".into());
                // Two may have had the name.
                let it = |n: &Named| n.is_yours(&name) && n.mark == mark;
                inner.presets.retain(plugin, |n| !it(n));
            }
        }
        Ok(Vec::new())
    }

    /// Puts what became of the user's preset `name` in the open request's
    /// log, when Co-Producer did it. No song has it, so comparing the song
    /// would not show it.
    fn log_file(inner: &mut Inner, plugin: &PluginRef, name: &PresetName, change: String) {
        let of = shown_name(&plugin.name);
        let thing = format!("{of} preset \"{}\"", shown_name(name.as_str()));
        Self::log_so_far(inner);
        Self::log_instead(
            inner,
            Some(ChangeItem {
                thing,
                change,
                co_producers: false,
            }),
        );
    }

    fn preset_work(&self, inner: &Inner, slot: u64, ask: Ask) -> Result<PresetWork, VizError> {
        let (slot, plugin) = preset_slot(inner, slot)?;
        let trash = crate::retention::trash_dir(inner.trash_dir.as_deref());
        let mut store = commands::store(trash);
        if inner.history.acting() {
            store = store.waiting(commands::CALL_WAIT);
        }
        let writes = matches!(ask, Ask::Save { .. } | Ask::Rename(..) | Ask::Delete(..));
        Ok(PresetWork {
            slot,
            plugin,
            store,
            ask,
            shown: false,
            _writes: writes.then(commands::Underway::begin),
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
            // In a plan of Co-Producer's the user's changes landed as it
            // began. One that waits now is what a plug-in did because of an
            // earlier step; as the user's it would stop the plan.
            if !inner.history.acting() {
                self.land_newest(&mut inner, None)?;
            }
        }
        let args = [
            ("slot".to_owned(), ArgValue::Int(slot.0 as i64)),
            ("preset".to_owned(), ArgValue::Text(name.clone())),
            ("from".to_owned(), ArgValue::Text("factory".to_owned())),
        ];
        let snapshot = self.run_mixer_edit("mixer.load_preset", LOAD_LABEL, &args)?;
        let mut inner = self.lock_inner();
        let Inner {
            presets, history, ..
        } = &mut *inner;
        presets.given(history.doc(), slot, Named::factory(name));
        Ok(snapshot)
    }

    /// A preset of the user's: the plug-in takes it first, then the song.
    fn load_own(
        &self,
        inner: &mut Inner,
        slot: PluginInstanceId,
        file: PresetFile,
        mark: FileMark,
    ) -> Result<Vec<String>, VizError> {
        let name = &file.name;
        let plugin = still_there(inner, slot, &file.plugin).ok_or_else(|| slot_gone(name))?;
        if let Some(why) = self.not_running(&plugin, slot)? {
            return Err(bad(why));
        }
        no_open_edit(inner)?;
        self.land_newest(inner, None)?;
        let was = self.shown_preset(inner, slot)?;
        let unchanged = self.unchanged_plugins(inner);
        Self::log_so_far(inner);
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
                        inner.presets.given(inner.history.doc(), slot, was);
                    }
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
            inner.stored_before(&unchanged);
            // The old sound went into the song without a step. Undo of a
            // whole request may come back to another one, without this name.
            let old = inner.history.before_last_step();
            let old = old.and_then(|d| Settings::of(d, slot));
            if let (Some(was), Some(before)) = (was, inner.history.peek_undo())
                && Settings::of(before, slot) == old
            {
                inner.presets.put_in(before, slot, was);
            }
            inner.version += 1;
            inner.news.params_changed.insert(slot.0);
            let item = preset_load_item(inner.doc(), slot, name.as_str());
            Self::log_instead(inner, Some(item));
        }
        // It played this sound already, which the song may not have: a patch
        // picked in the plug-in's window that it only reported. The name is
        // for the song's settings, so they have to be this sound.
        let in_song = changed || {
            let had = Settings::of(inner.doc(), slot);
            let history = &mut inner.history;
            let stored = timed(&plugin, "giving its settings", || {
                plugins::with(self.id, |p| {
                    p.is_some_and(|p| p.store_sound(history, slot, &riding).is_ok())
                })
            })?;
            inner.stored(&unchanged);
            // As in a save of a preset.
            Self::log_instead(inner, None);
            inner.news.doc_changed |= Settings::of(inner.doc(), slot) != had;
            stored
        };
        if in_song {
            let named = Named::yours(name, mark);
            inner.presets.given(inner.history.doc(), slot, named);
        }
        // The new state has the automated parameters somewhere else.
        self.sync_loaded_plugins(inner, &[slot]);
        Ok(notes)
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
            Some(SlotState::Failed(why)) => {
                let why = why.strip_prefix("failed: ").unwrap_or(&why);
                Some(format!("{} is not running: {why}.", plugin.name))
            }
            None => Some(format!("{} is not running.", plugin.name)),
        })
    }

    /// Whether the plug-in in `slot` holds what the song has for it, as far
    /// as it says.
    fn holds_the_song(&self, inner: &Inner, p: &PluginHost, slot: PluginInstanceId) -> bool {
        let doc = inner.doc();
        let mut moving = automated_params(doc, slot);
        moving.extend(inner.riding_of(slot));
        let unstored = p.uncommitted(slot);
        !inner.presets.is_dirty(doc, slot)
            && !inner.held_own.contains(&slot)
            && !p.pending_own_changes().contains(&slot)
            && unstored.iter().all(|(param, _)| moving.contains(param))
    }

    /// The preset `slot` shows: the one remembered for the song's settings,
    /// while the plug-in holds nothing else; for a built-in without one, the
    /// factory preset its values match.
    fn shown_preset(
        &self,
        inner: &Inner,
        slot: PluginInstanceId,
    ) -> Result<Option<Named>, VizError> {
        let doc = inner.doc();
        let builtin = doc
            .plugin_slot(slot)
            .is_some_and(|s| s.plugin.format == PluginFormat::Builtin);
        let remembered = inner.presets.get(doc, slot);
        plugins::with(self.id, |p| {
            let p = p?;
            if remembered.is_some() && self.holds_the_song(inner, p, slot) {
                return remembered.cloned();
            }
            let own = p.presets(slot).filter(|_| builtin)?;
            let name = own.names.get(own.current?)?.clone();
            Some(Named::factory(name))
        })
    }

    /// What slots show now, before plug-in settings are stored in the song
    /// without a change by the user ([`Session::keep_shown`]).
    pub(super) fn all_shown(&self, inner: &Inner) -> Vec<Showed> {
        let slots = inner.presets.shown.keys();
        slots.filter_map(|s| self.showed(inner, *s)).collect()
    }

    fn showed(&self, inner: &Inner, slot: PluginInstanceId) -> Option<Showed> {
        let named = self.shown_preset(inner, slot).ok()?;
        let same = plugins::with(self.id, |p| {
            p.is_some_and(|p| self.holds_the_song(inner, p, slot))
        });
        let settings = Settings::of(inner.doc(), slot).filter(|_| same.unwrap_or(false));
        Some(Showed {
            slot,
            named,
            settings,
        })
    }

    /// What `showed` ([`Session::all_shown`]) says is what the settings
    /// stored since hold too, though their bytes may be others.
    pub(super) fn keep_shown(inner: &mut Inner, showed: Vec<Showed>) {
        let Inner {
            presets, history, ..
        } = inner;
        let doc = history.doc();
        for s in showed {
            let Some(now) = Settings::of(doc, s.slot) else {
                continue;
            };
            let shown = presets.shown.entry(s.slot).or_default();
            if let Some(before) = s.settings {
                for saving in &mut shown.saving {
                    if saving.settings.contains(&before) && !saving.settings.contains(&now) {
                        saving.settings.push(now.clone());
                    }
                }
            }
            if let Some(named) = s.named {
                presets.put_in(doc, s.slot, named);
                presets.stored(doc, s.slot);
            }
        }
    }
}

/// The store finds a preset by the name in its file. One listed before may
/// be a file since then that says no name: a newer VizDAW wrote it, or it
/// was damaged.
fn why_gone(store: &PresetStore, plugin: &PluginRef, name: &PresetName) -> StoreError {
    let file = store
        .folder_path(plugin)
        .join(format!("{}.vizpreset", file_stem(name)));
    match read_header(&file, plugin) {
        Err(e @ (FileError::Newer | FileError::Damaged | FileError::NotAPreset)) => e.into(),
        _ => StoreError::Gone,
    }
}

/// `mark`, or without one that of the only preset `name`.
fn marked(
    store: &PresetStore,
    plugin: &PluginRef,
    name: &PresetName,
    mark: Option<FileMark>,
) -> Result<FileMark, StoreError> {
    match mark {
        Some(mark) => Ok(mark),
        None => store.only(plugin, name).map_err(|e| match e {
            StoreError::Gone => why_gone(store, plugin, name),
            e => e,
        }),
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

/// Refuses the preset `name` for a song that was closed since.
fn still_open(inner: &Inner, name: &str) -> Result<(), VizError> {
    if inner.closed {
        return Err(bad(format!(
            "The song the preset \"{name}\" was for is closed. Nothing was changed."
        )));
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
    slot_with_presets(inner.doc(), slot)
}

fn slot_with_presets(doc: &Document, slot: u64) -> Result<(PluginInstanceId, PluginRef), VizError> {
    let id = PluginInstanceId(slot);
    let plugin = doc.plugin_slot(id).map(|s| s.plugin.clone());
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
    factory_called(&factory_names(plugin), name).cloned()
}

/// `text` as the name of a new preset of `plugin`.
fn new_name(plugin: &PluginRef, text: &str) -> Result<PresetName, VizError> {
    new_preset_name(&factory_names(plugin), text).map_err(bad)
}

fn mark_of(text: &str) -> Result<FileMark, VizError> {
    FileMark::from_hex(text).ok_or_else(|| bad("The mark of a preset is 64 hexadecimal digits."))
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
        StoreError::Several => format!(
            "You have more than one {plugin_name} preset named \"{name}\". Use the menu of the plug-in's window, which lists each."
        ),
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
        StoreError::Busy => {
            return VizError::Io {
                message: "Another running copy of VizDAW is changing your presets. Wait until it is done, or quit it, and try again.".into(),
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
