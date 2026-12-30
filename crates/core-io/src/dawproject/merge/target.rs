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
//! **A device's identity.** Ours' slot for theirs' device is the slot of
//! that plug-in ([`find`]); when theirs' slot came from one of ours (Task
//! 2's [`Origins::slots`], with the file's tags), it must be that very
//! slot ([`pick`]): a slot ours removed, or swapped for another plug-in,
//! is not there. When theirs' device list lands (the strip step's device
//! change), [`Paired`] says which of ours' slots each of theirs' devices is
//! ([`pair`]); its curve then has that slot's key, and any other device's
//! is on the slot the step makes for it.

use crate::dawproject::import::Origins;
use crate::dawproject::record::{PStrip, StripIds};
use core_model::ids::PluginInstanceId;
use core_model::mixer::{PluginFormat, PluginSlot, Strip};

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

/// The slot of `at` among a strip's `devices` (with their slot IDs `ids`,
/// in the same order): the `n`-th slot of that plug-in.
pub(crate) fn find(devices: &[Device], ids: &[u64], at: &PluginAt) -> Option<u64> {
    devices
        .iter()
        .zip(ids)
        .filter(|(x, _)| x.0 == at.format && x.1 == at.id)
        .nth(at.n)
        .map(|(_, id)| *id)
}

/// [`find`], held to `origin` (ours' slot theirs' came from, when known):
/// the slot found must be that one.
pub(crate) fn pick(
    devices: &[Device],
    ids: &[u64],
    at: &PluginAt,
    origin: Option<u64>,
) -> Option<u64> {
    let found = find(devices, ids, at)?;
    origin.is_none_or(|x| x == found).then_some(found)
}

/// Ours' slot theirs' device `at` came from (Task 2's origins), when the
/// file's tags name one.
pub(crate) fn origin_of(
    strip: &PStrip,
    ids: &StripIds,
    origins: &Origins,
    at: &PluginAt,
) -> Option<u64> {
    let slot = find(&strip.devices, &ids.devices, at)?;
    origins.slots.get(&PluginInstanceId(slot)).copied()
}

/// One of a strip's own devices, for [`pair`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Own<'a> {
    /// Its plug-in: format and ID.
    pub(crate) plugin: (&'a str, &'a str),
    /// Its slot in the project the file came from, when known.
    pub(crate) slot: Option<u64>,
    /// It holds a file's `Equalizer` mapped onto the bundled EQ: all its
    /// values are the file's and it has no settings of its own, so once a
    /// list changed it is a new device, never a slot of ours.
    pub(crate) mapped: bool,
}

/// `devices` (with their slots `ids`) as [`Own`]s.
pub(crate) fn owns<'a>(devices: &'a [Device], ids: &[u64]) -> Vec<Own<'a>> {
    devices
        .iter()
        .enumerate()
        .map(|(i, d)| Own {
            plugin: (&d.0, &d.1),
            slot: ids.get(i).copied(),
            mapped: false,
        })
        .collect()
}

/// For each of `to`, its place in `from` when it is that very device, each
/// place at most once. Two equal lists pair place by place (nothing in them
/// changed). Else, always between slots of one plug-in, the surest first:
///
/// 1. the slot the file's tag or ID names;
/// 2. the devices both lists start with; or, when more of them agree that
///    way, with the first of either list, or of both, left out (the EQ);
/// 3. the first slot of that plug-in not yet taken.
pub(crate) fn pair(from: &[Own<'_>], to: &[Own<'_>]) -> Vec<Option<usize>> {
    let same = |i: usize, j: usize| match (from.get(i), to.get(j)) {
        (Some(a), Some(b)) => a.plugin == b.plugin,
        _ => false,
    };
    if from.len() == to.len() && (0..to.len()).all(|k| same(k, k)) {
        return (0..to.len()).map(Some).collect();
    }
    let mut out: Vec<Option<usize>> = vec![None; to.len()];
    let take = |out: &mut Vec<Option<usize>>, i: usize, j: usize| {
        if same(i, j)
            && to.get(j).is_some_and(|b| !b.mapped)
            && !out.contains(&Some(i))
            && let Some(x) = out.get_mut(j)
            && x.is_none()
        {
            *x = Some(i);
        }
    };
    for (j, b) in to.iter().enumerate() {
        if let Some(i) = b
            .slot
            .and_then(|s| from.iter().position(|a| a.slot == Some(s)))
        {
            take(&mut out, i, j);
        }
    }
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
    for (j, b) in to.iter().enumerate() {
        if b.mapped || out.get(j).is_some_and(Option::is_some) {
            continue;
        }
        let free = (0..from.len()).find(|&i| same(i, j) && !out.contains(&Some(i)));
        if let Some(i) = free {
            take(&mut out, i, j);
        }
    }
    out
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

/// Theirs' devices on a strip beside ours', by their place in theirs' list
/// (the track's instrument first).
#[derive(Debug, Clone, Default)]
pub(crate) struct Paired {
    /// Ours' slot that each is.
    pub(crate) ours: Vec<Option<u64>>,
    /// Each as a curve's key names it once theirs' list lands: as ours' slot
    /// it is, else as a slot past every one ours has of that plug-in.
    pub(crate) at: Vec<PluginAt>,
    /// How many of them are the track's instrument, which the merge never
    /// changes.
    pub(crate) instruments: usize,
}

impl Paired {
    pub(crate) fn new(ours: Side<'_>, theirs: Side<'_>, origins: &Origins) -> Paired {
        let (io, it) = (ours.instruments(), theirs.instruments());
        let own_ours = owns(
            ours.devices.get(io..).unwrap_or_default(),
            ours.ids.get(io..).unwrap_or_default(),
        );
        let mut own_theirs = owns(theirs.devices.get(it..).unwrap_or_default(), &[]);
        for (o, slot) in own_theirs.iter_mut().zip(own_slots(theirs.strip)) {
            o.slot = origins.slots.get(&slot.id).copied();
            o.mapped = slot.state.is_none() && !slot.params.is_empty();
        }
        // The instruments are one when they hold one plug-in.
        let instrument = |k: usize| {
            let (a, b) = (ours.devices.get(k)?, theirs.devices.get(k)?);
            (k < io && a.0 == b.0 && a.1 == b.1).then_some(k)
        };
        let places: Vec<Option<usize>> = (0..it)
            .map(instrument)
            .chain(
                pair(&own_ours, &own_theirs)
                    .into_iter()
                    .map(|p| p.map(|i| io.saturating_add(i))),
            )
            .collect();
        let mut at: Vec<PluginAt> = Vec::with_capacity(places.len());
        for (j, place) in places.iter().enumerate() {
            let Some(d) = theirs.devices.get(j) else {
                break;
            };
            let named = place.and_then(|i| PluginAt::of(ours.devices, i));
            at.push(named.unwrap_or_else(|| {
                let plugin = |x: &Device| x.0 == d.0 && x.1 == d.1;
                let new = theirs.devices.iter().zip(&places).take(j);
                PluginAt {
                    format: d.0.clone(),
                    id: d.1.clone(),
                    n: ours
                        .devices
                        .iter()
                        .filter(|x| plugin(x))
                        .count()
                        .saturating_add(new.filter(|(x, p)| p.is_none() && plugin(x)).count()),
                }
            }));
        }
        Paired {
            ours: places
                .iter()
                .map(|p| p.and_then(|i| ours.ids.get(i).copied()))
                .collect(),
            at,
            instruments: it,
        }
    }

    /// The place in theirs' list of the device a landed curve's key names;
    /// `None` when ours will not hold it (theirs' swapped instrument).
    pub(crate) fn place(&self, at: &PluginAt) -> Option<usize> {
        let k = self.at.iter().position(|x| x == at)?;
        let held = k >= self.instruments || self.ours.get(k).is_some_and(Option::is_some);
        held.then_some(k)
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
/// side's curve has its key. `landed` gives the names of a strip's devices
/// where theirs' device list lands ([`Paired::at`]).
pub(crate) fn key<'l>(
    name: &str,
    tag: usize,
    row: impl Fn(usize) -> Option<usize>,
    strips: &[PStrip],
    landed: impl Fn(usize) -> Option<&'l [PluginAt]>,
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
            .and_then(|(c, d)| match landed(c) {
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
