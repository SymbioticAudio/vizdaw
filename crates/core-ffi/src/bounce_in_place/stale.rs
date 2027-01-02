//! Whether a file is still what the song plays when it is ready.
//!
//! The song is compared with what it was ([`Depends`]). A plug-in's settings
//! are the bytes it gave when they were last stored, and it may give others
//! for the same sound: with the song's automation in them, or with a clock.
//! [`Alike`] knows which bytes were stored while nobody had changed anything.

use super::depends::{Depends, File, PartSound, Whose};
use super::{listed, once};
use core_model::document::{DestKind, Document};
use core_model::ids::{PluginInstanceId, StateBlobId, StripId};
use core_model::mixer::{ParamId, PluginSlot, Strip};
use core_model::query::ResolvedEvent;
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

/// The parts that sound otherwise than when their bounce began, by their
/// index, with whose doing it is. Nobody's: only the song's end moved.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Stale(BTreeMap<usize, BTreeSet<Whose>>);

impl Stale {
    pub(super) fn add(&mut self, part: usize, whose: impl IntoIterator<Item = Whose>) {
        self.0.entry(part).or_default().extend(whose);
    }

    /// What is in either.
    pub(crate) fn and(mut self, other: Stale) -> Stale {
        for (part, whose) in other.0 {
            self.add(part, whose);
        }
        self
    }

    /// What the user is told, if anything: `names` are the parts', and `key`
    /// names a channel. A change of the sources comes first, then one of a
    /// channel they listen to.
    pub(crate) fn sentence(
        &self,
        names: &[String],
        key: impl Fn(StripId) -> String,
    ) -> Option<String> {
        if self.0.is_empty() {
            return None;
        }
        let of = |hit: &dyn Fn(&BTreeSet<Whose>) -> bool| {
            let parts = self.0.iter().filter(|(_, w)| hit(w));
            once(parts.filter_map(|(i, _)| names.get(*i).cloned()))
        };
        let were = |n: &[String]| if n.len() == 1 { "was" } else { "were" };
        let sources = of(&|w| w.contains(&Whose::Source));
        if !sources.is_empty() {
            let they = if sources.len() == 1 { "it" } else { "they" };
            return Some(format!(
                "{} changed while {they} {} being bounced, so nothing was added.",
                listed(&sources),
                were(&sources)
            ));
        }
        let keys: BTreeSet<StripId> = self
            .0
            .values()
            .flatten()
            .filter_map(|w| match w {
                Whose::Key(s) => Some(*s),
                Whose::Source => None,
            })
            .collect();
        if keys.is_empty() {
            let all = of(&|_| true);
            return Some(format!(
                "The song's end moved while {} {} being bounced, so nothing was added. Try again.",
                listed(&all),
                were(&all)
            ));
        }
        let parts = of(&|w| !w.is_empty());
        let listen = if parts.len() == 1 {
            "listens"
        } else {
            "listen"
        };
        let (keys, parts, were) = (
            listed(&once(keys.into_iter().map(key))),
            listed(&parts),
            were(&parts),
        );
        Some(format!(
            "{keys}, which {parts} {listen} to, changed while {parts} {were} being bounced, \
             so nothing was added."
        ))
    }
}

/// The parts of `was` that sound otherwise in `now`: the song is another, or
/// one of the `touched` plug-ins plays in them. What `alike` says of a
/// plug-in's settings holds.
pub(crate) fn changed(
    was: &Depends,
    mut now: Depends,
    alike: &Alike,
    touched: &BTreeSet<PluginInstanceId>,
) -> Stale {
    let mut stale = Stale::default();
    if was.rate != now.rate || was.song != now.song || was.parts.len() != now.parts.len() {
        for i in 0..was.parts.len() {
            stale.add(i, [Whose::Source]);
        }
        return stale;
    }
    for (i, (was, now)) in was.parts.iter().zip(&mut now.parts).enumerate() {
        let mut turned = BTreeSet::new();
        now.each_slot(&mut |whose, s| {
            alike.as_begun(s);
            if touched.contains(&s.id) {
                turned.insert(whose);
            }
        });
        if was != now {
            stale.add(i, was.differs(now));
        }
        if !turned.is_empty() {
            stale.add(i, turned);
        }
    }
    stale
}

/// Whose items are others in `a` than in `b`. `of` says whose an item is.
fn others<'a, T: PartialEq + 'a>(
    a: impl Iterator<Item = &'a T> + Clone,
    b: impl Iterator<Item = &'a T> + Clone,
    of: impl Fn(&T) -> Whose + Copy,
) -> BTreeSet<Whose> {
    let all: BTreeSet<Whose> = a.clone().chain(b.clone()).map(of).collect();
    let same = |w: &Whose| {
        let its = |x: &&T| of(x) == *w;
        a.clone().filter(its).eq(b.clone().filter(its))
    };
    all.into_iter().filter(|w| !same(w)).collect()
}

impl PartSound {
    /// Whose doing it is that `now` is not the same. When the song's end moved,
    /// what is heard or not only for that is nobody's.
    fn differs(&self, now: &PartSound) -> BTreeSet<Whose> {
        let mut out = BTreeSet::new();
        if self.part != now.part || self.loose != now.loose || self.own != now.own {
            out.insert(Whose::Source);
        }
        let key = |s: &Strip| Whose::Key(s.id);
        out.extend(others(self.keys.iter(), now.keys.iter(), key));
        for (a, b) in [(self, now), (now, self)] {
            let other = a.vcas.iter().filter(|v| !b.vcas.contains(v));
            out.extend(other.flat_map(|v| &v.keys).map(|s| Whose::Key(*s)));
        }
        out.extend(others(
            self.instruments.iter(),
            now.instruments.iter(),
            |x| x.0,
        ));
        out.extend(others(self.effects.iter(), now.effects.iter(), |x| x.0));
        let moved = self.end != now.end;
        let end = self.end.min(now.end);
        let heard = |x: &&(Whose, ResolvedEvent)| !moved || x.1.tick <= end;
        out.extend(others(
            self.events.iter().filter(heard),
            now.events.iter().filter(heard),
            |x| x.0,
        ));
        // A file that only one has came with an event.
        let gone = |p: &PartSound, f: &File| p.missing.files.contains(&f.media);
        for a in &self.files {
            let there = now.files.iter().find(|b| b.media == a.media);
            if there.is_some_and(|b| !a.same_audio(b) || gone(self, a) != gone(now, b)) {
                out.insert(a.whose);
            }
        }
        let slots = |p: &PartSound| p.missing.slots.iter().copied().collect::<BTreeSet<_>>();
        let gone = &slots(self) ^ &slots(now);
        if !gone.is_empty() {
            out.extend(self.slots().filter(|(_, s)| gone.contains(s)).map(|x| x.0));
        }
        if out.is_empty() && !moved {
            out.insert(Whose::Source);
        }
        out
    }

    /// Every plug-in it is heard through, with whose it is.
    fn slots(&self) -> impl Iterator<Item = (Whose, PluginInstanceId)> + '_ {
        let own = self.own.iter().flat_map(|(_, _, slots)| slots);
        let own = own.map(|s| (Whose::Source, s.id));
        let keys = self
            .keys
            .iter()
            .flat_map(|s| s.chain().map(|p| (Whose::Key(s.id), p.id)));
        let played = self.instruments.iter().filter_map(|(w, d)| match &d.kind {
            DestKind::PluginInstrument { slot } => Some((*w, slot.id)),
            _ => None,
        });
        own.chain(keys).chain(played)
    }

    /// The same, to change them.
    fn each_slot(&mut self, f: &mut dyn FnMut(Whose, &mut PluginSlot)) {
        for (_, _, slots) in &mut self.own {
            slots.iter_mut().for_each(|p| f(Whose::Source, p));
        }
        for s in &mut self.keys {
            let whose = Whose::Key(s.id);
            s.eq.iter_mut().for_each(|p| f(whose, p));
            s.inserts.iter_mut().for_each(|p| f(whose, p));
        }
        for (whose, d) in &mut self.instruments {
            if let DestKind::PluginInstrument { slot } = &mut d.kind {
                f(*whose, slot);
            }
        }
    }
}
