//! An automation curve's target, read one way by the decision and the
//! apply (Task 7 fix round 6, automation case B).
//!
//! **The key.** Each side names a track's curve by its places on that side
//! ("fader 2", "send 2 0", "param 2 1 7": the strip, a send and a device by
//! index). [`key`] gives the strip as its row of `matches.strips` and a
//! send by its target's row ("send 1 3"), so a curve of theirs and one of
//! ours on the same send have one key, whatever order the two strips hold
//! their sends in. A plug-in parameter names its device by the slot's
//! plug-in (format and ID) and which slot of that plug-in it is on the
//! strip ("param 1 clap:org.example.Comp#0 7"), never by its place in the
//! strip's list (Task 7 fix round 6, case B follow-up).
//!
//! **Where it lands.** [`resolve`] finds a key's target in ours through a
//! [`Holds`]: `decide` asks it of ours as the merge will leave it (ours'
//! strips, sends and devices, the buses it adds and the sends its strip
//! step adds), `apply` of the document it is editing. A curve `decide`
//! cannot resolve is listed under [`super::text::NOT_APPLIED`] and runs no
//! command; one it can is placed by the apply, after the strip step when
//! its send or device is made there.
//!
//! **A device's identity.** When theirs' slot came from one of ours (Task
//! 2's [`Origins::slots`], with the file's tags), a curve needs that very
//! slot ([`very_slot`]): one ours removed, or swapped for another plug-in,
//! is not there. [`Paired`] says which of ours' slots each of base's and
//! theirs' devices is ([`pair`]): its curve has that slot's key on every
//! side, whatever comes before it in the lists. Any other device of theirs
//! is there only when theirs' device list lands (the strip step's device
//! change), as the slot the step makes for it.

use crate::dawproject::import::Origins;
use crate::dawproject::record::{Identity, PStrip};
use core_model::ids::PluginInstanceId;
use core_model::mixer::{PluginFormat, PluginSlot, Strip};
use std::collections::{BTreeMap, BTreeSet};

/// A projection's device: format, plug-in ID, bypass, state hash.
pub(crate) type Device = (String, String, bool, Option<u64>);

/// A device as a curve's key names it: its plug-in, and which slot of
/// that plug-in it is on its strip (0 for the first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginAt {
    pub(crate) format: String,
    pub(crate) id: String,
    pub(crate) n: usize,
}

impl PluginAt {
    /// Device `d` of `devices`.
    fn of(devices: &[Device], d: usize) -> Option<PluginAt> {
        let (format, id, ..) = devices.get(d)?;
        let n = devices
            .iter()
            .take(d)
            .filter(|x| x.0 == *format && x.1 == *id)
            .count();
        Some(PluginAt {
            format: format.clone(),
            id: id.clone(),
            n,
        })
    }

    /// As one word of a key: "clap:org.example.Comp#0" (a space, `#` or
    /// `%` in the ID escaped).
    fn word(&self) -> String {
        let esc = |x: &str| {
            x.replace('%', "%25")
                .replace(' ', "%20")
                .replace('#', "%23")
                .replace(':', "%3A")
        };
        format!("{}:{}#{}", esc(&self.format), esc(&self.id), self.n)
    }

    fn parse(w: &str) -> Option<PluginAt> {
        let un = |x: &str| {
            x.replace("%3A", ":")
                .replace("%23", "#")
                .replace("%20", " ")
                .replace("%25", "%")
        };
        let (rest, n) = w.rsplit_once('#')?;
        let (format, id) = rest.split_once(':')?;
        Some(PluginAt {
            format: un(format),
            id: un(id),
            n: n.parse().ok()?,
        })
    }
}

/// Whether ours' slot for device `k` of theirs' strip `t` is the very slot
/// it came from, when the file's tags name one: a curve on a slot ours
/// removed does not go to one ours added in its place.
pub(crate) fn very_slot(
    k: usize,
    paired: &Paired,
    t: usize,
    theirs: &Identity,
    origins: &Origins,
) -> bool {
    let slot = theirs.strips.get(t).and_then(|s| s.devices.get(k));
    let origin = slot.and_then(|s| origins.slots.get(&PluginInstanceId(*s)));
    origin.is_none_or(|o| paired.ours.get(k) == Some(&Some(*o)))
}

/// One of a strip's own devices, for [`pair`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Own<'a> {
    /// Its plug-in: format and ID.
    pub(crate) plugin: (&'a str, &'a str),
    /// Its slot in the exported project, when known: a slot base has. One
    /// made since, a device with no tag and one whose tag names no slot of
    /// base's have none.
    pub(crate) slot: Option<u64>,
    /// It holds a file's `Equalizer` mapped onto the bundled EQ: all its
    /// values are the file's and it has no settings of its own, so once a
    /// list changed it is a new device, never a slot of ours.
    pub(crate) mapped: bool,
}

/// For each of `to`, its place in `from` when it is that very device, each
/// place at most once. Always between slots of one plug-in, never between
/// two that are known to be different slots, the surest first:
///
/// 1. the slot the file's tag or ID names;
/// 2. in two lists of the same plug-ins, the one at its place (nothing in
///    them changed); else the devices both lists start with; or, when more
///    of them agree that way, with the first of either list, or of both,
///    left out (the EQ);
/// 3. the first slot of that plug-in not yet taken.
pub(crate) fn pair(from: &[Own<'_>], to: &[Own<'_>]) -> Vec<Option<usize>> {
    let plugin = |i: usize, j: usize| match (from.get(i), to.get(j)) {
        (Some(a), Some(b)) => a.plugin == b.plugin,
        _ => false,
    };
    let slots = |i: usize, j: usize| Some((from.get(i)?.slot?, to.get(j)?.slot?));
    let same = |i: usize, j: usize| plugin(i, j) && slots(i, j).is_none_or(|(a, b)| a == b);
    let alike = from.len() == to.len() && (0..to.len()).all(|k| plugin(k, k));
    let mut out: Vec<Option<usize>> = vec![None; to.len()];
    let take = |out: &mut Vec<Option<usize>>, i: usize, j: usize| {
        if same(i, j)
            && (alike || to.get(j).is_some_and(|b| !b.mapped))
            && !out.contains(&Some(i))
            && let Some(x) = out.get_mut(j)
            && x.is_none()
        {
            *x = Some(i);
        }
    };
    for j in 0..to.len() {
        let named = |i: &usize| slots(*i, j).is_some_and(|(a, b)| a == b);
        if let Some(i) = (0..from.len()).find(named) {
            take(&mut out, i, j);
        }
    }
    if alike {
        for k in 0..to.len() {
            take(&mut out, k, k);
        }
    } else {
        let run = |(i, j): (usize, usize)| (0..).take_while(|k| same(i + k, j + k)).count();
        let mut start = ((0, 0), run((0, 0)));
        for at in [(1, 1), (0, 1), (1, 0)] {
            if run(at) > start.1 {
                start = (at, run(at));
            }
        }
        let ((i, j), n) = start;
        for k in 0..n {
            take(&mut out, i + k, j + k);
        }
    }
    for (j, b) in to.iter().enumerate() {
        if b.mapped || out.get(j).is_some_and(Option::is_some) {
            continue;
        }
        if let Some(i) = (0..from.len()).find(|&i| same(i, j) && !out.contains(&Some(i))) {
            take(&mut out, i, j);
        }
    }
    out
}

/// Whether [`pair`]'s answer for a list of `n` devices says nothing
/// changed: the same devices in the same order.
fn unchanged(n: usize, pairs: &[Option<usize>]) -> bool {
    pairs.len() == n && pairs.iter().enumerate().all(|(k, p)| *p == Some(k))
}

/// One side of a [`Paired`]: a strip, with its projection's devices and
/// their slots.
#[derive(Clone, Copy)]
pub(crate) struct Side<'a> {
    pub(crate) strip: &'a Strip,
    pub(crate) devices: &'a [Device],
    pub(crate) ids: &'a [u64],
}

impl Side<'_> {
    /// How many devices come before the strip's own: its track's
    /// instrument.
    fn instruments(&self) -> usize {
        self.devices
            .len()
            .saturating_sub(own_slots(self.strip).count())
    }
}

/// Base's strip, as the snapshot keeps it.
#[derive(Clone, Copy)]
pub(crate) struct BaseSide<'a> {
    pub(crate) devices: &'a [Device],
    /// Their slots; none in a format-1 snapshot.
    pub(crate) ids: &'a [u64],
    /// How many of them are the track's instrument.
    pub(crate) instruments: usize,
}

/// A strip's devices on the three sides, matched ([`pair`]). Places are in
/// each side's list, the track's instrument first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Paired {
    /// Per device of theirs, ours' slot that it is.
    pub(crate) ours: Vec<Option<u64>>,
    /// Per device of theirs, its name in a curve's key: ours' slot that it
    /// is, else base's device that it is, else one past every one of those.
    pub(crate) at: Vec<PluginAt>,
    /// How many of theirs are the track's instrument, which the merge never
    /// changes.
    pub(crate) instruments: usize,
    /// Per device of base, its name in a curve's key.
    pub(crate) base_at: Vec<PluginAt>,
    /// Per device of base, its places in theirs' list and in ours', when
    /// both still have it.
    pub(crate) places: Vec<Option<(usize, usize)>>,
    /// Whether the strips' own lists hold the same devices in the same
    /// order: base's and theirs', base's and ours', theirs' and ours'.
    pub(crate) same: [bool; 3],
    /// Whether theirs' own list lands on ours' (decided so).
    pub(crate) lands: bool,
}

impl Paired {
    /// `base`: none for a strip new on both sides. `known`: every slot of
    /// base's, the only ones a tag can name.
    pub(crate) fn new(
        base: Option<BaseSide<'_>>,
        ours: Side<'_>,
        theirs: Side<'_>,
        origins: &Origins,
        known: &BTreeSet<u64>,
    ) -> Paired {
        fn own<'a>(devices: &'a [Device], skip: usize) -> Vec<Own<'a>> {
            let rest = devices.iter().skip(skip);
            rest.map(|d| Own {
                plugin: (&d.0, &d.1),
                slot: None,
                mapped: false,
            })
            .collect()
        }
        let base = base.unwrap_or(BaseSide {
            devices: &[],
            ids: &[],
            instruments: 0,
        });
        let (ib, io, it) = (base.instruments, ours.instruments(), theirs.instruments());
        let mut own_base = own(base.devices, ib);
        let mut own_ours = own(ours.devices, io);
        let mut own_theirs = own(theirs.devices, it);
        for (o, slot) in own_theirs.iter_mut().zip(own_slots(theirs.strip)) {
            let tag = origins.slots.get(&slot.id).copied();
            o.slot = tag.filter(|x| known.contains(x));
            o.mapped = slot.state.is_none() && !slot.params.is_empty();
        }
        // Without a tag on theirs' strip, base's devices are matched with
        // ours' as theirs' are, by the plug-ins alone: known slots on one
        // side only would match one device of theirs with two.
        if own_theirs.iter().any(|o| o.slot.is_some()) {
            for (list, ids, skip) in [(&mut own_base, base.ids, ib), (&mut own_ours, ours.ids, io)]
            {
                for (o, id) in list.iter_mut().zip(ids.iter().skip(skip)) {
                    o.slot = Some(*id).filter(|x| known.contains(x));
                }
            }
        }
        let theirs_ours = pair(&own_ours, &own_theirs);
        let base_ours = pair(&own_ours, &own_base);
        let theirs_base = pair(&own_base, &own_theirs);
        let same = [
            unchanged(own_base.len(), &theirs_base),
            unchanged(own_ours.len(), &base_ours),
            unchanged(own_ours.len(), &theirs_ours),
        ];
        // With the instruments, which are one when they hold one plug-in.
        let whole = |a: (&[Device], usize), b: (&[Device], usize), pairs: Vec<Option<usize>>| {
            let instrument = |k: usize| {
                let (x, y) = (a.0.get(k)?, b.0.get(k)?);
                (k < a.1 && x.0 == y.0 && x.1 == y.1).then_some(k)
            };
            let own = pairs.into_iter().map(|p| p.map(|i| a.1.saturating_add(i)));
            (0..b.1).map(instrument).chain(own).collect::<Vec<_>>()
        };
        let (b, o, t) = ((base.devices, ib), (ours.devices, io), (theirs.devices, it));
        let theirs_ours = whole(o, t, theirs_ours);
        let base_ours = whole(o, b, base_ours);
        let theirs_base = whole(b, t, theirs_base);

        // A name past every one taken of its plug-in.
        let mut taken: BTreeMap<(String, String), usize> = BTreeMap::new();
        for d in ours.devices {
            *taken.entry((d.0.clone(), d.1.clone())).or_default() += 1;
        }
        let mut fresh = |d: &Device| {
            let n = taken.entry((d.0.clone(), d.1.clone())).or_default();
            let at = PluginAt {
                format: d.0.clone(),
                id: d.1.clone(),
                n: *n,
            };
            *n = n.saturating_add(1);
            at
        };
        let in_ours = |p: &Option<usize>| p.and_then(|i| PluginAt::of(ours.devices, i));
        let mut base_at = Vec::with_capacity(base.devices.len());
        for (d, p) in base.devices.iter().zip(&base_ours) {
            base_at.push(in_ours(p).unwrap_or_else(|| fresh(d)));
        }
        let mut at = Vec::with_capacity(theirs.devices.len());
        for ((d, p), k) in theirs.devices.iter().zip(&theirs_ours).zip(&theirs_base) {
            // Base's device ours no longer has.
            let gone = k
                .filter(|k| base_ours.get(*k).is_some_and(Option::is_none))
                .and_then(|k| base_at.get(k).cloned());
            at.push(in_ours(p).or(gone).unwrap_or_else(|| fresh(d)));
        }
        let places = base_ours
            .iter()
            .map(|o| {
                let o = (*o)?;
                let t = theirs_ours.iter().position(|x| *x == Some(o))?;
                Some((t, o))
            })
            .collect();
        Paired {
            ours: theirs_ours
                .iter()
                .map(|p| p.and_then(|i| ours.ids.get(i).copied()))
                .collect(),
            at,
            instruments: it,
            base_at,
            places,
            same,
            lands: false,
        }
    }

    /// The place in theirs' list of the device a curve's key names; `None`
    /// when ours, as the merge leaves it, does not hold it.
    pub(crate) fn place(&self, at: &PluginAt) -> Option<usize> {
        let k = self.at.iter().position(|x| x == at)?;
        let lands = self.lands && k >= self.instruments;
        (lands || self.ours.get(k).is_some_and(Option::is_some)).then_some(k)
    }
}

/// A strip's own slots that a projection lists: the EQ slot, then the
/// inserts, without VizDAW's built-in effects, which no file holds
/// (`Chan::slots`).
pub(crate) fn own_slots(s: &Strip) -> impl Iterator<Item = &PluginSlot> {
    s.eq.iter()
        .chain(s.inserts.iter())
        .filter(|x| !is_builtin(x))
}

/// Whether `slot` holds one of VizDAW's built-in effects.
pub(crate) fn is_builtin(slot: &PluginSlot) -> bool {
    slot.plugin.format == PluginFormat::Builtin
}

/// [`key`]'s mark for a strip on theirs' side only (`decide`'s
/// `Side::Theirs`).
pub(crate) const THEIRS: usize = 1;
/// [`key`]'s mark for a strip on ours' side only (`decide`'s `Side::Ours`).
pub(crate) const OURS: usize = 2;

/// Side `tag`'s curve `name`, as its projection names it, keyed as the
/// merge compares it: the strip as its row (`row`), a send by its target's
/// row (through `strips`, that side's). A strip or send target with no row
/// is on that side only: it keeps its place, marked `@tag`, so no other
/// side's curve has its key. `named` gives the names of a strip's devices
/// where it is matched ([`Paired`]).
pub(crate) fn key<'l>(
    name: &str,
    tag: usize,
    row: impl Fn(usize) -> Option<usize>,
    strips: &[PStrip],
    named: impl Fn(usize) -> Option<&'l [PluginAt]>,
) -> String {
    let mut words: Vec<String> = name.split(' ').map(str::to_owned).collect();
    let c = words.get(1).and_then(|c| c.parse::<usize>().ok());
    let mark = |w: &mut String, k: Option<usize>| match k {
        Some(k) => *w = k.to_string(),
        None => *w = format!("{w}@{tag}"),
    };
    if words.first().is_some_and(|w| w == "send") {
        // The send's target, and which send to it this is (a strip may
        // send to one strip twice).
        let to = c
            .zip(words.get(2).and_then(|i| i.parse::<usize>().ok()))
            .and_then(|(c, i)| {
                let sends = &strips.get(c)?.sends;
                let to = sends.get(i)?.0;
                Some((to, sends.iter().take(i).filter(|x| x.0 == to).count()))
            });
        if let Some(w) = words.get_mut(2) {
            match to.and_then(|(to, n)| Some((row(to)?, n))) {
                Some((k, 0)) => *w = k.to_string(),
                Some((k, n)) => *w = format!("{k}#{n}"),
                None => *w = format!("{w}@{tag}"),
            }
        }
    }
    if words.first().is_some_and(|w| w == "param") {
        let at = c
            .zip(words.get(2).and_then(|d| d.parse::<usize>().ok()))
            .and_then(|(c, d)| match named(c) {
                Some(at) => at.get(d).cloned(),
                None => PluginAt::of(&strips.get(c)?.devices, d),
            });
        if let Some(w) = words.get_mut(2) {
            match at {
                Some(at) => *w = at.word(),
                None => *w = format!("{w}@{tag}"),
            }
        }
    }
    if let Some(w) = words.get_mut(1) {
        mark(w, c.and_then(&row));
    }
    words.join(" ")
}

/// The strip's row and the send's target row that a send curve's key names.
pub(crate) fn send_of(key: &str) -> Option<(usize, usize)> {
    let mut words = key.split(' ');
    if words.next() != Some("send") {
        return None;
    }
    let strip = words.next()?.parse().ok()?;
    Some((strip, send_word(words.next()?)?.0))
}

/// The strip's row and the plug-in that a plug-in curve's key names.
pub(crate) fn plugin_of(key: &str) -> Option<(usize, PluginAt)> {
    let mut words = key.split(' ');
    if words.next() != Some("param") {
        return None;
    }
    let row = words.next()?.parse().ok()?;
    Some((row, PluginAt::parse(words.next()?)?))
}

/// What ours holds, as [`resolve`] asks it. Strips are rows of
/// `matches.strips`.
pub(crate) trait Holds {
    /// Ours' strip.
    type Strip: Copy;
    /// One of its sends.
    type Send;
    /// One of its device slots.
    type Slot;
    /// Ours' strip for row `row`.
    fn strip(&self, row: usize) -> Option<Self::Strip>;
    /// Strip `from`'s `n`-th send to strip `to`, each with its row.
    fn send(
        &self,
        from: (usize, Self::Strip),
        to: (usize, Self::Strip),
        n: usize,
    ) -> Option<Self::Send>;
    /// Strip `strip`'s (of row `row`) slot for theirs' device `at`.
    fn slot(&self, strip: (usize, Self::Strip), at: &PluginAt) -> Option<Self::Slot>;
}

/// Where a curve lands in ours.
pub(crate) enum Landing<H: Holds> {
    Fader(H::Strip),
    Pan(H::Strip),
    Mute(H::Strip),
    Send(H::Strip, H::Send),
    /// A device slot's parameter, by its stable ID.
    Param(H::Slot, u64),
}

/// Why a curve does not land in ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    /// Ours has no strip for it.
    Strip,
    /// Its strip has no send to the strip of that row (`None`: a strip
    /// ours has no row for).
    Send(Option<usize>),
    /// Its strip has no slot of that plug-in, or not the one theirs'
    /// came from (removed or swapped here).
    Plugin,
}

/// Where curve `key` (a [`key`]) lands in `ours`, or why it does not.
pub(crate) fn resolve<H: Holds>(key: &str, ours: &H) -> Result<Landing<H>, Missing> {
    let words: Vec<&str> = key.split(' ').collect();
    let n = |i: usize| words.get(i).and_then(|w| w.parse::<usize>().ok());
    let row = n(1).ok_or(Missing::Strip)?;
    let strip = ours.strip(row).ok_or(Missing::Strip)?;
    match words.first().copied() {
        Some("fader") => Ok(Landing::Fader(strip)),
        Some("pan") => Ok(Landing::Pan(strip)),
        Some("mute") => Ok(Landing::Mute(strip)),
        Some("send") => {
            let (to, k) = words
                .get(2)
                .and_then(|w| send_word(w))
                .ok_or(Missing::Send(None))?;
            let target = ours.strip(to).ok_or(Missing::Send(Some(to)))?;
            let send = ours
                .send((row, strip), (to, target), k)
                .ok_or(Missing::Send(Some(to)))?;
            Ok(Landing::Send(strip, send))
        }
        Some("param") => {
            let at = words
                .get(2)
                .and_then(|w| PluginAt::parse(w))
                .ok_or(Missing::Plugin)?;
            let q = words
                .get(3)
                .and_then(|w| w.parse::<u64>().ok())
                .ok_or(Missing::Plugin)?;
            let slot = ours.slot((row, strip), &at).ok_or(Missing::Plugin)?;
            Ok(Landing::Param(slot, q))
        }
        _ => Err(Missing::Strip),
    }
}

/// A send key's target word ("3", or "3#1" for the second send to row
/// 3): the target's row and which send to it.
pub(crate) fn send_word(w: &str) -> Option<(usize, usize)> {
    match w.split_once('#') {
        Some((to, n)) => Some((to.parse().ok()?, n.parse().ok()?)),
        None => Some((w.parse().ok()?, 0)),
    }
}
