//! Whether a file is still what the song plays when it is ready.
//!
//! The song is compared with what it was ([`Depends`]). A plug-in's settings
//! are the bytes it gave when they were last stored, and it may give others
//! for the same sound: with the song's automation in them, or with a clock.
//! [`Alike`] knows which bytes were stored while nobody had changed anything.

use super::depends::{Depends, PartSound};
use core_model::document::{DestKind, Document};
use core_model::ids::{PluginInstanceId, StateBlobId};
use core_model::mixer::{ParamId, PluginSlot};
use std::collections::{BTreeMap, BTreeSet};

/// A plug-in's settings in the song.
#[derive(Clone, PartialEq)]
struct Settings {
    state: Option<StateBlobId>,
    params: BTreeMap<ParamId, f64>,
}

impl Settings {
    fn of(p: &PluginSlot) -> Settings {
        Settings {
            state: p.state,
            params: p.params.iter().map(|(k, v)| (*k, *v)).collect(),
        }
    }
}

/// Every plug-in's settings when a bounce began, and those that were stored
/// since and sound the same.
pub(crate) struct Alike(BTreeMap<PluginInstanceId, Vec<Settings>>);

impl Alike {
    /// The settings of `slots` in `doc`.
    pub(crate) fn new(doc: &Document, slots: &BTreeSet<PluginInstanceId>) -> Alike {
        let slots = slots.iter().filter_map(|id| doc.plugin_slot(*id));
        Alike(slots.map(|p| (p.id, vec![Settings::of(p)])).collect())
    }

    /// The plug-ins whose settings in `doc` sound as they did.
    pub(crate) fn unchanged(&self, doc: &Document) -> BTreeSet<PluginInstanceId> {
        let ids = self.0.keys().copied();
        ids.filter(|id| doc.plugin_slot(*id).is_some_and(|p| self.knows(p)))
            .collect()
    }

    fn knows(&self, p: &PluginSlot) -> bool {
        self.0
            .get(&p.id)
            .is_some_and(|all| all.contains(&Settings::of(p)))
    }

    /// The settings of `slots` in `doc` sound as they did too.
    pub(crate) fn add(&mut self, doc: &Document, slots: &BTreeSet<PluginInstanceId>) {
        for p in slots.iter().filter_map(|id| doc.plugin_slot(*id)) {
            if !self.knows(p) {
                self.0.entry(p.id).or_default().push(Settings::of(p));
            }
        }
    }

    /// Puts the settings that `p` had at the start in it, if it sounds so.
    fn as_begun(&self, p: &mut PluginSlot) {
        let first = self.0.get(&p.id).and_then(|all| all.first());
        if let Some(first) = first.filter(|_| self.knows(p)) {
            p.state = first.state;
            p.params = first.params.iter().map(|(k, v)| (*k, *v)).collect();
        }
    }
}

/// The parts of `was`, by their index, that sound otherwise in `now`: the
/// song is another, or one of the `touched` plug-ins plays in them. What
/// `alike` says of a plug-in's settings holds.
pub(crate) fn changed(
    was: &Depends,
    mut now: Depends,
    alike: &Alike,
    touched: &BTreeSet<PluginInstanceId>,
) -> Vec<usize> {
    let all = 0..was.parts.len();
    if was.rate != now.rate || was.song != now.song || was.parts.len() != now.parts.len() {
        return all.collect();
    }
    for p in &mut now.parts {
        p.each_slot(&mut |s| alike.as_begun(s));
    }
    let mut differs = |i: &usize| {
        let Some(p) = now.parts.get_mut(*i) else {
            return true;
        };
        let mut hit = was.parts.get(*i) != Some(p);
        p.each_slot(&mut |s| hit |= touched.contains(&s.id));
        hit
    };
    all.filter(|i| differs(i)).collect()
}

impl PartSound {
    /// Every plug-in it is heard through.
    fn each_slot(&mut self, f: &mut dyn FnMut(&mut PluginSlot)) {
        for (_, _, slots) in &mut self.own {
            slots.iter_mut().for_each(&mut *f);
        }
        for s in &mut self.keys {
            s.eq.iter_mut().for_each(&mut *f);
            s.inserts.iter_mut().for_each(&mut *f);
        }
        for d in &mut self.instruments {
            if let DestKind::PluginInstrument { slot } = &mut d.kind {
                f(slot);
            }
        }
    }
}
