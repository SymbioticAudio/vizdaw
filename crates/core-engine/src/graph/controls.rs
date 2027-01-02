//! Automatable mixer controls of a render graph (Plan 4d Rulings 11, 13):
//! every strip's fader, pan, mute and solo and every send's level, the
//! static value the mixer gave each, and the override automation set.
//! Each strip also links to its VCAs, whose offsets, mutes and solos a
//! commit hears (groups-vcas Task 4, spec §2a). A strip's `base`/`over`
//! stay its own fader: only `commit` adds the VCAs (preflight F12).
//! Built off the audio thread; set, committed and adopted on it. // RT

use crate::graph::dsp::strip_gains;
use crate::schedule::automation::{AutoDest, StripParam};
use core_model::automation::{fader_db, fader_norm, pan_norm, pan_of, switch_on};
use core_model::groups::{heard_db, vca_sum};
use core_model::ids::{StripId, VcaId};
use core_model::mixer::{db_to_gain, pan_gains};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A send as the mixer set it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SendSpec {
    /// Position in the strip's sends.
    pub index: u16,
    /// Level in dB.
    pub level_db: f64,
    /// On.
    pub enabled: bool,
}

/// What an edge is that a strip feeds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FeedKind {
    /// The strip's main output.
    Output,
    /// A send.
    Send(SendSpec),
    /// A loop with an output of its own: it leaves the strip at the looper,
    /// so only mute and solo act on it, where it arrives ([`LoopClock`]).
    /// Its gain is [`loop_gain`].
    Loop,
}

/// The gain of a loop's edge into its output, on both sides: that of a
/// strip at 0 dB and centred. // RT
pub fn loop_gain() -> f32 {
    pan_gains(0.0).0 as f32
}

/// An edge a strip feeds: input `input` (its position in that node's
/// `StripSpec::inputs`) of node `to`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeedSpec {
    /// Target node.
    pub to: usize,
    /// Input position in the target's spec.
    pub input: usize,
    /// What it is.
    pub kind: FeedKind,
}

/// One strip's static controls and what it feeds, from the mixer.
#[derive(Debug, Clone, PartialEq)]
pub struct StripControlSpec {
    /// The strip.
    pub strip: StripId,
    /// Its graph node.
    pub node: usize,
    /// Fader in dB.
    pub gain_db: f64,
    /// Pan −1 … +1.
    pub pan: f64,
    /// Pan applies (not master).
    pub apply_pan: bool,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
    /// Its output, its sends and its loops that have an output.
    pub feeds: Vec<FeedSpec>,
    /// Strips audible while it is soloed: itself, everything it reaches and
    /// everything reaching it (sidechains excluded).
    pub solo_keeps: Vec<StripId>,
    /// The VCAs it belongs to, by VCA ID.
    pub vcas: Vec<VcaId>,
}

/// A VCA's static controls, from the mixer: its level is an offset on its
/// members' faders; its mute and solo count as theirs (spec §2a).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VcaControlSpec {
    /// The VCA.
    pub vca: VcaId,
    /// Level in dB.
    pub gain_db: f64,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Vals {
    db: f64,
    pan: f64,
    mute: bool,
    solo: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Over {
    db: Option<f64>,
    pan: Option<f64>,
    mute: Option<bool>,
    solo: Option<bool>,
}

#[derive(Debug)]
struct CtlStrip {
    strip: StripId,
    node: usize,
    apply_pan: bool,
    base: Vals,
    over: Over,
    feeds: Range<usize>,
    keeps: Range<usize>,
    /// Its VCAs: a range of [`Controls::links`].
    vca_links: Range<usize>,
}

/// A VCA: `base` is its static (dB, mute, solo); `over_db` its level
/// automation (set by `set_vca`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CtlVca {
    vca: VcaId,
    base: (f64, bool, bool),
    over_db: Option<f64>,
}

#[derive(Debug)]
struct CtlFeed {
    /// Index into the graph's inputs.
    input: usize,
    /// The send, or `None` for the main output.
    send: Option<SendSpec>,
    over_db: Option<f64>,
}

/// A loop with an output of its own.
#[derive(Debug, Clone, Copy)]
struct CtlLoop {
    /// The place of its strip in [`Controls::strips`].
    strip: usize,
    /// Index into the graph's inputs.
    input: usize,
}

/// A strip's mute and solo as automation has them at one [`LoopClock`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Switches {
    mute: Option<bool>,
    solo: Option<bool>,
}

/// The loops that arrive at their outputs at the same time. That need not be
/// when their strip's main output arrives at its own, so they have the
/// automated mutes and solos of their own moment of the song.
#[derive(Debug)]
struct LoopClock {
    /// Their arrival: the input time of the nodes they feed.
    at: u64,
    /// A range of [`Controls::loops`].
    loops: Range<usize>,
    /// By strip, as [`Controls::strips`].
    over: Box<[Switches]>,
}

/// A graph's controls (empty for graphs built without a mixer).
#[derive(Debug, Default)]
pub struct Controls {
    /// Sorted by strip.
    strips: Box<[CtlStrip]>,
    feeds: Box<[CtlFeed]>,
    /// The routed loops by arrival, then by strip.
    loops: Box<[CtlLoop]>,
    /// One per arrival of a routed loop, by arrival; none without one.
    clocks: Box<[LoopClock]>,
    /// Per strip, bit words of the strips its solo keeps.
    keeps: Box<[u64]>,
    /// Sorted by VCA.
    vcas: Box<[CtlVca]>,
    /// Indexes into `vcas`, a range per strip (`CtlStrip::vca_links`).
    links: Box<[u32]>,
    /// Scratch: the audible strips.
    audible: Box<[u64]>,
    any_override: bool,
    /// Overrides were dropped: the next commit writes the static values.
    dirty: bool,
    /// Every commit's overrides, for the control thread.
    mirror: Arc<OverrideSnapshot>,
}

/// No override, in an [`OverrideSnapshot`] slot.
const NONE: u64 = u64::MAX;

/// `v` as an [`OverrideSnapshot`] slot. // RT
fn slot(v: Option<f64>) -> u64 {
    v.map_or(NONE, f64::to_bits)
}

/// The override an [`OverrideSnapshot`] slot holds. // RT
fn unslot(a: &AtomicU64) -> Option<f64> {
    match a.load(Ordering::Relaxed) {
        NONE => None,
        b => Some(f64::from_bits(b)),
    }
}

#[derive(Debug)]
struct SnapStrip {
    strip: StripId,
    base: Vals,
    feeds: Range<usize>,
    /// Fader dB, pan, mute (0/1), solo (0/1).
    over: [AtomicU64; 4],
}

#[derive(Debug)]
struct SnapFeed {
    send: Option<SendSpec>,
    over_db: AtomicU64,
}

#[derive(Debug)]
struct SnapVca {
    vca: VcaId,
    base: (f64, bool, bool),
    over_db: AtomicU64,
}

/// The automation overrides a graph's controls held at their last commit,
/// readable off the audio thread: a rebuilt engine starts from them, so a
/// device change while stopped keeps automated values until the user moves
/// them (Plan 4d Ruling 13, final review Minor 1). Lock-free; written by
/// the audio thread at each commit.
#[derive(Debug, Default)]
pub struct OverrideSnapshot {
    strips: Box<[SnapStrip]>,
    feeds: Box<[SnapFeed]>,
    vcas: Box<[SnapVca]>,
}

impl OverrideSnapshot {
    /// Whether any override is held.
    pub fn is_empty(&self) -> bool {
        self.strips
            .iter()
            .all(|s| s.over.iter().all(|a| unslot(a).is_none()))
            && self.feeds.iter().all(|f| unslot(&f.over_db).is_none())
            && self.vcas.iter().all(|v| unslot(&v.over_db).is_none())
    }

    /// The fader override (dB) of `strip`, if any.
    pub fn fader_db(&self, strip: StripId) -> Option<f64> {
        self.strips
            .iter()
            .find(|s| s.strip == strip)
            .and_then(|s| unslot(&s.over[0]))
    }

    /// The override `dest` held at the last commit, normalised as
    /// automation is (plan 5e-1 Ruling 26). Not RT.
    pub fn value(&self, dest: AutoDest) -> Option<f64> {
        let (strip, slot) = match dest {
            AutoDest::Strip(s, p) => (s, Some(p)),
            AutoDest::Send(s, _) => (s, None),
            AutoDest::Plugin(..) => return None,
            AutoDest::Vca(id) => {
                let v = self.vcas.iter().find(|v| v.vca == id)?;
                return unslot(&v.over_db).map(fader_norm);
            }
        };
        let s = self.strips.iter().find(|s| s.strip == strip)?;
        let over = |i: usize| s.over.get(i).and_then(unslot);
        match (slot, dest) {
            (Some(StripParam::Fader), _) => over(0).map(fader_norm),
            (Some(StripParam::Pan), _) => over(1).map(pan_norm),
            (Some(StripParam::Mute), _) => over(2),
            (Some(StripParam::Solo), _) => over(3),
            (None, AutoDest::Send(_, index)) => self
                .feeds
                .get(s.feeds.clone())?
                .iter()
                .find(|f| f.send.is_some_and(|x| x.index == index))
                .and_then(|f| unslot(&f.over_db))
                .map(fader_norm),
            (None, _) => None,
        }
    }

    /// Controls holding these overrides, for [`Controls::adopt`]. Not RT.
    fn controls(&self) -> Controls {
        let strips = self
            .strips
            .iter()
            .map(|s| CtlStrip {
                strip: s.strip,
                node: 0,
                apply_pan: false,
                base: s.base,
                over: Over {
                    db: unslot(&s.over[0]),
                    pan: unslot(&s.over[1]),
                    mute: unslot(&s.over[2]).map(|v| v != 0.0),
                    solo: unslot(&s.over[3]).map(|v| v != 0.0),
                },
                feeds: s.feeds.clone(),
                keeps: 0..0,
                vca_links: 0..0,
            })
            .collect();
        let feeds = self
            .feeds
            .iter()
            .map(|f| CtlFeed {
                input: 0,
                send: f.send,
                over_db: unslot(&f.over_db),
            })
            .collect();
        let vcas = self
            .vcas
            .iter()
            .map(|v| CtlVca {
                vca: v.vca,
                base: v.base,
                over_db: unslot(&v.over_db),
            })
            .collect();
        Controls {
            strips,
            feeds,
            vcas,
            ..Controls::default()
        }
    }
}

impl Controls {
    /// The controls of `specs` and their VCAs `vcas`; `input(node, k)` is
    /// the graph's index of input `k` of node `node` (`None`: the graph
    /// dropped that edge), and `arrival(node)` its input time. A strip's
    /// link to a VCA not in `vcas` is dropped. Not RT.
    pub(crate) fn build(
        specs: &[StripControlSpec],
        vcas: &[VcaControlSpec],
        input: impl Fn(usize, usize) -> Option<usize>,
        arrival: impl Fn(usize) -> u64,
    ) -> Controls {
        let mut vcas: Vec<CtlVca> = vcas
            .iter()
            .map(|v| CtlVca {
                vca: v.vca,
                base: (v.gain_db, v.mute, v.solo),
                over_db: None,
            })
            .collect();
        vcas.sort_by_key(|v| v.vca);
        vcas.dedup_by_key(|v| v.vca);
        let mut links: Vec<u32> = Vec::new();
        let mut sorted: Vec<&StripControlSpec> = specs.iter().collect();
        sorted.sort_by_key(|s| s.strip);
        sorted.dedup_by_key(|s| s.strip);
        let index: BTreeMap<StripId, usize> = sorted
            .iter()
            .enumerate()
            .map(|(i, s)| (s.strip, i))
            .collect();
        let n = sorted.len();
        let words = n.div_ceil(64);
        let mut strips = Vec::with_capacity(n);
        let mut feeds = Vec::new();
        let mut loops: BTreeMap<u64, Vec<CtlLoop>> = BTreeMap::new();
        let mut keeps = vec![0u64; n * words];
        for (i, s) in sorted.iter().enumerate() {
            let first = feeds.len();
            for f in &s.feeds {
                let Some(input) = input(f.to, f.input) else {
                    continue;
                };
                let send = match f.kind {
                    FeedKind::Output => None,
                    FeedKind::Send(send) => Some(send),
                    FeedKind::Loop => {
                        let at = loops.entry(arrival(f.to)).or_default();
                        at.push(CtlLoop { strip: i, input });
                        continue;
                    }
                };
                feeds.push(CtlFeed {
                    input,
                    send,
                    over_db: None,
                });
            }
            for k in &s.solo_keeps {
                if let Some(j) = index.get(k) {
                    if let Some(w) = keeps.get_mut(i * words + j / 64) {
                        *w |= 1u64 << (j % 64);
                    }
                }
            }
            let first_link = links.len();
            for v in &s.vcas {
                let Ok(k) = vcas.binary_search_by_key(v, |x| x.vca) else {
                    continue;
                };
                let Ok(k) = u32::try_from(k) else {
                    continue;
                };
                if !links.get(first_link..).is_some_and(|l| l.contains(&k)) {
                    links.push(k);
                }
            }
            strips.push(CtlStrip {
                strip: s.strip,
                node: s.node,
                apply_pan: s.apply_pan,
                base: Vals {
                    db: s.gain_db,
                    pan: s.pan,
                    mute: s.mute,
                    solo: s.solo,
                },
                over: Over::default(),
                feeds: first..feeds.len(),
                keeps: i * words..(i + 1) * words,
                vca_links: first_link..links.len(),
            });
        }
        let mirror = Arc::new(OverrideSnapshot {
            strips: strips
                .iter()
                .map(|s: &CtlStrip| SnapStrip {
                    strip: s.strip,
                    base: s.base,
                    feeds: s.feeds.clone(),
                    over: std::array::from_fn(|_| AtomicU64::new(NONE)),
                })
                .collect(),
            feeds: feeds
                .iter()
                .map(|f: &CtlFeed| SnapFeed {
                    send: f.send,
                    over_db: AtomicU64::new(NONE),
                })
                .collect(),
            vcas: vcas
                .iter()
                .map(|v| SnapVca {
                    vca: v.vca,
                    base: v.base,
                    over_db: AtomicU64::new(NONE),
                })
                .collect(),
        });
        let mut first = 0;
        let clocks = loops
            .iter()
            .map(|(at, l)| {
                let from = first;
                first += l.len();
                LoopClock {
                    at: *at,
                    loops: from..first,
                    over: vec![Switches::default(); n].into_boxed_slice(),
                }
            })
            .collect();
        Controls {
            strips: strips.into_boxed_slice(),
            feeds: feeds.into_boxed_slice(),
            loops: loops.into_values().flatten().collect(),
            clocks,
            keeps: keeps.into_boxed_slice(),
            vcas: vcas.into_boxed_slice(),
            links: links.into_boxed_slice(),
            audible: vec![0u64; words].into_boxed_slice(),
            any_override: false,
            dirty: false,
            mirror,
        }
    }

    /// The overrides of every commit, for the control thread. Not RT.
    pub(crate) fn snapshot(&self) -> Arc<OverrideSnapshot> {
        Arc::clone(&self.mirror)
    }

    /// Takes the overrides `snap` holds, as [`Controls::adopt`] takes an
    /// old graph's (another engine's, after a device rebuild); true when
    /// one was taken. Not RT.
    pub(crate) fn adopt_snapshot(&mut self, snap: &OverrideSnapshot) -> bool {
        self.adopt(&snap.controls())
    }

    /// Mirrors the overrides for the control thread. // RT
    pub(crate) fn publish(&self) {
        for (s, m) in self.strips.iter().zip(self.mirror.strips.iter()) {
            let o = s.over;
            let b = |v: Option<bool>| v.map(|v| if v { 1.0 } else { 0.0 });
            for (a, v) in m.over.iter().zip([o.db, o.pan, b(o.mute), b(o.solo)]) {
                a.store(slot(v), Ordering::Relaxed);
            }
        }
        for (f, m) in self.feeds.iter().zip(self.mirror.feeds.iter()) {
            m.over_db.store(slot(f.over_db), Ordering::Relaxed);
        }
        for (v, m) in self.vcas.iter().zip(self.mirror.vcas.iter()) {
            m.over_db.store(slot(v.over_db), Ordering::Relaxed);
        }
    }

    /// The position of `strip` in `strips`. // RT
    fn find(&self, strip: StripId) -> Option<usize> {
        self.strips.binary_search_by_key(&strip, |s| s.strip).ok()
    }

    /// The VCA `vca` (by binary search). // RT
    fn vca(&self, vca: VcaId) -> Option<&CtlVca> {
        let i = self.vcas.binary_search_by_key(&vca, |v| v.vca).ok()?;
        self.vcas.get(i)
    }

    /// The static value (normalised, as automation's) of a strip control,
    /// a send or a VCA's fader; `None` for plugins and unknown controls.
    /// // RT
    pub(crate) fn base_of(&self, dest: AutoDest) -> Option<f64> {
        let strip = match dest {
            AutoDest::Strip(s, _) | AutoDest::Send(s, _) => s,
            AutoDest::Plugin(..) => return None,
            AutoDest::Vca(v) => return self.vca(v).map(|v| fader_norm(v.base.0)),
        };
        let s = self.find(strip).and_then(|i| self.strips.get(i))?;
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        match dest {
            AutoDest::Strip(_, StripParam::Fader) => Some(fader_norm(s.base.db)),
            AutoDest::Strip(_, StripParam::Pan) => Some(pan_norm(s.base.pan)),
            AutoDest::Strip(_, StripParam::Mute) => Some(on(s.base.mute)),
            AutoDest::Strip(_, StripParam::Solo) => Some(on(s.base.solo)),
            AutoDest::Send(_, index) => self
                .feeds
                .get(s.feeds.clone())?
                .iter()
                .find_map(|f| f.send.filter(|x| x.index == index))
                .map(|x| fader_norm(x.level_db)),
            AutoDest::Plugin(..) | AutoDest::Vca(_) => None,
        }
    }

    /// The value (normalised, as automation's) a strip control, a send or
    /// a VCA's fader plays now: its override, else its static value;
    /// `None` for plugins and unknown controls (Task 5 review I1). A
    /// strip's fader is its own, without its VCAs (preflight F12). // RT
    pub(crate) fn heard_of(&self, dest: AutoDest) -> Option<f64> {
        let strip = match dest {
            AutoDest::Strip(s, _) | AutoDest::Send(s, _) => s,
            AutoDest::Plugin(..) => return None,
            AutoDest::Vca(v) => {
                return self
                    .vca(v)
                    .map(|v| fader_norm(v.over_db.unwrap_or(v.base.0)));
            }
        };
        let s = self.find(strip).and_then(|i| self.strips.get(i))?;
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        let (o, b) = (s.over, s.base);
        match dest {
            AutoDest::Strip(_, StripParam::Fader) => Some(fader_norm(o.db.unwrap_or(b.db))),
            AutoDest::Strip(_, StripParam::Pan) => Some(pan_norm(o.pan.unwrap_or(b.pan))),
            AutoDest::Strip(_, StripParam::Mute) => Some(on(o.mute.unwrap_or(b.mute))),
            AutoDest::Strip(_, StripParam::Solo) => Some(on(o.solo.unwrap_or(b.solo))),
            AutoDest::Send(_, index) => self.feeds.get(s.feeds.clone())?.iter().find_map(|f| {
                let send = f.send.filter(|x| x.index == index)?;
                Some(fader_norm(f.over_db.unwrap_or(send.level_db)))
            }),
            AutoDest::Plugin(..) | AutoDest::Vca(_) => None,
        }
    }

    /// How many arrivals the routed loops have; 0 without one. // RT
    pub(crate) fn clocks(&self) -> usize {
        self.clocks.len()
    }

    /// The arrival of the loops of `clock`, if `strip`'s `p` acts on one of
    /// them: its own mute, and any strip's solo. // RT
    pub(crate) fn clock_arrival(&self, clock: usize, strip: StripId, p: StripParam) -> Option<u64> {
        let c = self.clocks.get(clock)?;
        let acts = match p {
            StripParam::Fader | StripParam::Pan => false,
            StripParam::Mute => {
                let loops = self.loops.get(c.loops.clone())?;
                let i = self.find(strip)?;
                loops.binary_search_by_key(&i, |l| l.strip).is_ok()
            }
            StripParam::Solo => true,
        };
        acts.then_some(c.at)
    }

    /// Automation's value (normalised) for `strip`'s mute or solo as the
    /// loops of `clock` hear it. // RT
    pub(crate) fn set_switch(&mut self, clock: usize, strip: StripId, p: StripParam, v: f64) {
        let Some(i) = self.find(strip) else {
            return;
        };
        let over = self.clocks.get_mut(clock).and_then(|c| c.over.get_mut(i));
        let Some(o) = over else {
            return;
        };
        match p {
            StripParam::Fader | StripParam::Pan => return,
            StripParam::Mute => o.mute = Some(switch_on(v)),
            StripParam::Solo => o.solo = Some(switch_on(v)),
        }
        self.any_override = true;
    }

    /// The song stands still: every routed loop hears the mutes and solos of
    /// the strips as they are now. True when that changes one. // RT
    pub(crate) fn join_clocks(&mut self) -> bool {
        let mut changed = false;
        for c in self.clocks.iter_mut() {
            for (o, s) in c.over.iter_mut().zip(self.strips.iter()) {
                let now = Switches {
                    mute: s.over.mute,
                    solo: s.over.solo,
                };
                changed |= std::mem::replace(o, now) != now;
            }
        }
        self.dirty |= changed;
        changed
    }

    /// Automation's value (normalised) for `strip`'s `p`; the routed loops
    /// have theirs from [`Controls::set_switch`]. // RT
    pub(crate) fn set_strip(&mut self, strip: StripId, p: StripParam, v: f64) {
        let Some(i) = self.find(strip) else {
            return;
        };
        let Some(s) = self.strips.get_mut(i) else {
            return;
        };
        match p {
            StripParam::Fader => s.over.db = Some(fader_db(v)),
            StripParam::Pan => s.over.pan = Some(pan_of(v)),
            StripParam::Mute => s.over.mute = Some(switch_on(v)),
            StripParam::Solo => s.over.solo = Some(switch_on(v)),
        }
        self.any_override = true;
    }

    /// Automation's level (normalised) for send `index` of `strip`. // RT
    pub(crate) fn set_send(&mut self, strip: StripId, index: u16, v: f64) {
        let Some(range) = self
            .find(strip)
            .and_then(|i| self.strips.get(i))
            .map(|s| s.feeds.clone())
        else {
            return;
        };
        for f in self.feeds.get_mut(range).into_iter().flatten() {
            if f.send.is_some_and(|s| s.index == index) {
                f.over_db = Some(fader_db(v));
                self.any_override = true;
            }
        }
    }

    /// Automation's level (normalised) for VCA `vca`'s fader: an offset
    /// on its members' faders at the next commit. // RT
    pub(crate) fn set_vca(&mut self, vca: VcaId, v: f64) {
        let Ok(i) = self.vcas.binary_search_by_key(&vca, |x| x.vca) else {
            return;
        };
        if let Some(c) = self.vcas.get_mut(i) {
            c.over_db = Some(fader_db(v));
            self.any_override = true;
        }
    }

    /// Drops the overrides of the controls `driven` says no lane drives;
    /// the next commit writes their static values. // RT
    pub(crate) fn release(&mut self, driven: impl Fn(AutoDest) -> bool) {
        for s in self.strips.iter_mut() {
            let id = s.strip;
            if !driven(AutoDest::Strip(id, StripParam::Fader)) {
                s.over.db = None;
            }
            if !driven(AutoDest::Strip(id, StripParam::Pan)) {
                s.over.pan = None;
            }
            if !driven(AutoDest::Strip(id, StripParam::Mute)) {
                s.over.mute = None;
            }
            if !driven(AutoDest::Strip(id, StripParam::Solo)) {
                s.over.solo = None;
            }
            for f in self.feeds.get_mut(s.feeds.clone()).into_iter().flatten() {
                if let Some(send) = f.send {
                    if !driven(AutoDest::Send(id, send.index)) {
                        f.over_db = None;
                    }
                }
            }
        }
        for c in self.clocks.iter_mut() {
            for (o, s) in c.over.iter_mut().zip(self.strips.iter()) {
                if !driven(AutoDest::Strip(s.strip, StripParam::Mute)) {
                    o.mute = None;
                }
                if !driven(AutoDest::Strip(s.strip, StripParam::Solo)) {
                    o.solo = None;
                }
            }
        }
        for v in self.vcas.iter_mut() {
            if !driven(AutoDest::Vca(v.vca)) {
                v.over_db = None;
            }
        }
        self.dirty = true;
        self.any_override = self.has_overrides();
    }

    /// Whether any override is held. // RT
    fn has_overrides(&self) -> bool {
        self.strips.iter().any(|s| s.over != Over::default())
            || self.feeds.iter().any(|f| f.over_db.is_some())
            || self.vcas.iter().any(|v| v.over_db.is_some())
            || (self.clocks.iter()).any(|c| c.over.iter().any(|o| *o != Switches::default()))
    }

    /// What `s`'s VCAs add to it: their summed offset in dB (by the
    /// model's `vca_sum`), whether one mutes it and whether one solos it.
    /// // RT
    fn vca_state(&self, s: &CtlStrip) -> (f64, bool, bool) {
        let links = self.links.get(s.vca_links.clone()).unwrap_or(&[]);
        let linked = || {
            links
                .iter()
                .filter_map(|k| self.vcas.get(usize::try_from(*k).ok()?))
        };
        let offset = vca_sum(linked().map(|v| v.over_db.unwrap_or(v.base.0)));
        (
            offset,
            linked().any(|v| v.base.1),
            linked().any(|v| v.base.2),
        )
    }

    /// Takes `old`'s overrides for the controls whose static value did not
    /// change (Plan 4d Ruling 13); true when one was taken. // RT
    pub(crate) fn adopt(&mut self, old: &Controls) -> bool {
        for s in self.strips.iter_mut() {
            let Some(o) = old.find(s.strip).and_then(|j| old.strips.get(j)) else {
                continue;
            };
            if o.base.db == s.base.db {
                s.over.db = o.over.db;
            }
            if o.base.pan == s.base.pan {
                s.over.pan = o.over.pan;
            }
            if o.base.mute == s.base.mute {
                s.over.mute = o.over.mute;
            }
            if o.base.solo == s.base.solo {
                s.over.solo = o.over.solo;
            }
            let olds = old.feeds.get(o.feeds.clone()).unwrap_or(&[]);
            for f in self.feeds.get_mut(s.feeds.clone()).into_iter().flatten() {
                let Some(send) = f.send else {
                    continue;
                };
                let same = olds.iter().find(|of| {
                    of.send.is_some_and(|x| {
                        x.index == send.index
                            && x.level_db == send.level_db
                            && x.enabled == send.enabled
                    })
                });
                if let Some(of) = same {
                    f.over_db = of.over_db;
                }
            }
        }
        for v in self.vcas.iter_mut() {
            let old_v = old
                .vcas
                .binary_search_by_key(&v.vca, |x| x.vca)
                .ok()
                .and_then(|j| old.vcas.get(j));
            if let Some(o) = old_v {
                if o.base.0 == v.base.0 {
                    v.over_db = o.over_db;
                }
            }
        }
        // Loops that arrive when loops did in `old` go on from there, others
        // from their strip.
        for c in self.clocks.iter_mut() {
            let was = (old.clocks.binary_search_by_key(&c.at, |x| x.at).ok())
                .and_then(|i| old.clocks.get(i));
            for (o, s) in c.over.iter_mut().zip(self.strips.iter()) {
                (o.mute, o.solo) = (s.over.mute, s.over.solo);
                let Some(j) = old.find(s.strip) else {
                    continue;
                };
                let (Some(w), Some(base)) = (
                    was.and_then(|c| c.over.get(j)),
                    old.strips.get(j).map(|o| o.base),
                ) else {
                    continue;
                };
                if base.mute == s.base.mute {
                    o.mute = w.mute;
                }
                if base.solo == s.base.solo {
                    o.solo = w.solo;
                }
            }
        }
        self.any_override = self.has_overrides();
        self.any_override
    }

    /// Notes in `audible` the strips that are heard under the solos of now,
    /// or of a loop clock: all, when nothing is soloed. // RT
    fn mark_audible(&mut self, clock: Option<usize>) {
        // Taken out while the rest is read: an empty box has no memory.
        let mut audible = std::mem::take(&mut self.audible);
        let over = clock.and_then(|c| self.clocks.get(c)).map(|c| &*c.over);
        let soloed = |i: usize, s: &CtlStrip| {
            let solo = match over {
                Some(o) => o.get(i).and_then(|o| o.solo),
                None => s.over.solo,
            };
            solo.unwrap_or(s.base.solo) || self.vca_state(s).2
        };
        let mut any = false;
        audible.fill(0);
        for (i, s) in self.strips.iter().enumerate() {
            if soloed(i, s) {
                any = true;
                let keeps = self.keeps.get(s.keeps.clone()).unwrap_or(&[]);
                for (a, k) in audible.iter_mut().zip(keeps) {
                    *a |= *k;
                }
            }
        }
        if !any {
            audible.fill(u64::MAX);
        }
        self.audible = audible;
    }

    /// Whether `mark_audible` noted the strip at place `i`. // RT
    fn is_audible(&self, i: usize) -> bool {
        self.audible
            .get(i / 64)
            .is_some_and(|w| w & (1u64 << (i % 64)) != 0)
    }

    /// Writes the effective gains: `strip(node, gain_l, gain_r, audible)`
    /// per strip, which returns whether the strip's audibility changed,
    /// and `edge(input, gain, switched)` per fed edge, `switched` passing
    /// that change on (mute and solo switch hard, Plan 4d Ruling 11). The
    /// gains are those the mixer translation computes (`graph::mixer`):
    /// a strip plays at `heard_db(own fader, Σ its VCAs)`, is muted by its
    /// own mute or any VCA's, and is soloed by its own solo or any VCA's.
    /// A routed loop hears the mutes and solos of its [`LoopClock`].
    /// Writes nothing (false) when no override exists and none was
    /// dropped. // RT
    pub(crate) fn commit(
        &mut self,
        mut strip: impl FnMut(usize, f32, f32, bool) -> bool,
        mut edge: impl FnMut(usize, f32, bool),
    ) -> bool {
        if !self.any_override && !self.dirty {
            return false;
        }
        self.dirty = false;
        self.mark_audible(None);
        for (i, s) in self.strips.iter().enumerate() {
            let kept = self.is_audible(i);
            let (offset, vca_mute, _) = self.vca_state(s);
            let on = kept && !s.over.mute.unwrap_or(s.base.mute) && !vca_mute;
            let (gl, gr) = strip_gains(
                heard_db(s.over.db.unwrap_or(s.base.db), offset),
                s.over.pan.unwrap_or(s.base.pan),
                s.apply_pan,
            );
            let switched = strip(s.node, gl, gr, on);
            let pass = if on { 1.0 } else { 0.0 };
            for f in self.feeds.get(s.feeds.clone()).unwrap_or(&[]) {
                let gain = match f.send {
                    None => pass,
                    Some(send) => {
                        let level = if send.enabled {
                            db_to_gain(f.over_db.unwrap_or(send.level_db)) as f32
                        } else {
                            0.0
                        };
                        pass * level
                    }
                };
                edge(f.input, gain, switched);
            }
        }
        for clock in 0..self.clocks.len() {
            self.mark_audible(Some(clock));
            let Some(c) = self.clocks.get(clock) else {
                break;
            };
            for l in self.loops.get(c.loops.clone()).unwrap_or(&[]) {
                let Some(s) = self.strips.get(l.strip) else {
                    continue;
                };
                let mute = c.over.get(l.strip).and_then(|o| o.mute);
                let on = self.is_audible(l.strip)
                    && !mute.unwrap_or(s.base.mute)
                    && !self.vca_state(s).1;
                // It has only the two levels, and steps between them.
                edge(l.input, if on { loop_gain() } else { 0.0 }, true);
            }
        }
        self.publish();
        true
    }
}
