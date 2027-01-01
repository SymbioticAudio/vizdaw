//! Bounce in Place: whether the chosen tracks or regions can be bounced, what
//! would be made of them, and how they are rendered.
//!
//! **A pass** is one render from the song's start. It plays the chosen parts
//! alone on the channels it takes, and everything else as in the song, since
//! that may be a sidechain's key. Parts share a pass where that changes
//! nothing; [`share`] says when.
//!
//! **While it renders** the song can be edited. [`Depends`] holds all that a
//! render's sound depends on, so that a file is not put in the song when it is
//! no longer what the song plays.

use crate::bounce::strip_name;
use crate::co_producer::ChangeItemRow;
use crate::error::VizError;
use crate::loops_out::lost;
use crate::media::OfflineReasonRow;
use core_engine::bounce::window;
use core_engine::schedule::{PlayOnly, TempoTable};
use core_model::automation::AutomationTarget;
use core_model::command::bounce::{bounced_names, solo_notes};
use core_model::command::looper::LooperCmd;
use core_model::command::{Command, apply};
use core_model::diff::shown_name;
use core_model::document::{DestKind, Destination, Document, SlotOwner};
use core_model::error::ModelError;
use core_model::event::EventBody;
use core_model::ids::{DestId, EventId, LaneId, MediaId, PluginInstanceId, SeqId, StripId};
use core_model::lock::refuse_locked;
use core_model::looper::{LoopRow, LoopSet};
use core_model::mixer::{AuxSend, Mixer, Output, PluginSlot, Strip, StripKind};
use core_model::mixer_rules::{EdgeKind, routing_edges};
use core_model::query::bounced::{
    Part, Taken, audible_copy, in_part, loose_notes_overlap, part_plays_on,
    plays_on_between_regions, strip_of_event, taken, with_overlaps,
};
use core_model::query::routing::strip_for;
use core_model::query::{ResolvedEvent, flatten, seq_length};
use core_model::selection::ViewFilter;
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

mod depends;
mod files;
mod landed;
mod stale;

pub(crate) use depends::{Depends, depends, ridden};
pub use files::Made;
pub(crate) use files::{Job, run};
pub(crate) use landed::{Landed, command, made_no_sound};
pub(crate) use stale::{Alike, changed};

/// What to bounce in place.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct InPlaceRequestRow {
    /// The sequence.
    pub seq: u64,
    /// The tracks to bounce whole. Not looked at when there are `regions`.
    pub lanes: Vec<u64>,
    /// The regions and references to bounce, on any tracks. Empty: whole
    /// tracks.
    pub regions: Vec<u64>,
}

/// What Bounce in Place would do.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct InPlaceCheckRow {
    /// Set: it cannot run, and why.
    pub refusal: Option<String>,
    /// Set: ask this before starting.
    pub question: Option<String>,
    /// What it will do, one line for each source track, as Co-Producer's
    /// preview says it.
    pub will: Vec<ChangeItemRow>,
    /// What else to know.
    pub notes: Vec<String>,
}

/// What Bounce in Place added.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct InPlaceReportRow {
    /// The new tracks, from the top for each source.
    pub new_lanes: Vec<u64>,
    /// What to tell the user, in order.
    pub sentences: Vec<String>,
}

/// The answer when it cannot run.
pub(crate) fn refused(why: String) -> InPlaceCheckRow {
    InPlaceCheckRow {
        refusal: Some(why),
        ..InPlaceCheckRow::default()
    }
}

/// What the session does not have.
pub(crate) struct Gone<'a> {
    /// The plug-ins that could not load.
    pub slots: &'a BTreeSet<PluginInstanceId>,
    /// The offline media.
    pub media: &'a BTreeMap<MediaId, OfflineReasonRow>,
}

/// One render of the song.
pub(crate) struct Pass {
    /// The parts that play on `strips`.
    pub parts: Vec<Part>,
    /// The channels it takes, each with its part's index in
    /// [`InPlacePlan::parts`]. An instrument's channels are always together.
    pub strips: Vec<(usize, StripId)>,
    /// The song as this pass plays it: without the mutes and solos a bounce
    /// ignores, and without the loops that play through `strips`. Not for
    /// another pass.
    pub doc: Document,
}

/// How chosen parts are rendered.
pub struct InPlacePlan {
    /// The sequence.
    pub(crate) seq: SeqId,
    /// What is bounced, from the top track down, with the regions that go
    /// along. These, not the chosen ones, are muted when it lands.
    pub(crate) parts: Vec<Part>,
    /// The renders. None are left once it was rendered.
    pub(crate) passes: Vec<Pass>,
    /// How many regions of each part sound. None: all of the track is bounced.
    pub(crate) regions: Vec<Option<usize>>,
    /// To compare with [`depends`] of the song when it lands.
    pub(crate) depends: Depends,
    /// The song's rate.
    pub(crate) rate: u32,
    /// The longest tail, in frames.
    pub(crate) tail_cap: u64,
}

/// Not the songs in it.
impl std::fmt::Debug for InPlacePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InPlacePlan")
            .field("parts", &self.parts)
            .finish_non_exhaustive()
    }
}

/// The song as one part's render plays it.
struct Played {
    doc: Document,
    flat: Vec<ResolvedEvent>,
}

/// A part, and what sounds in its render.
struct Heard {
    /// With the regions that overlap the chosen ones.
    part: Part,
    /// How many regions that added.
    added: usize,
    /// How many of the regions sound.
    sounding: usize,
    /// Notes in no region change how the regions sound.
    loose: bool,
    /// Its MIDI effects play on after the regions.
    plays_on: bool,
    /// Where its render ends: what starts later is not heard.
    end: Tick,
    played: Rc<Played>,
    taken: Taken,
    /// The channels taken.
    own: BTreeSet<StripId>,
    /// The channels that key those, and all that reaches them.
    keys: BTreeSet<StripId>,
    /// The others with a loop that goes to one of `keys` by itself. Nothing
    /// else of them is heard there, but their mute silences it.
    loopers: BTreeSet<StripId>,
}

/// Where loop `l` of a looper on `strip` is heard; `None` is the main output.
fn goes_to(strip: StripId, l: &LoopRow) -> Option<StripId> {
    match l.output {
        None => Some(strip),
        Some(Output::Bus(bus)) => Some(bus),
        Some(_) => None,
    }
}

/// Whether a loop of `p`, on `strip`, is heard through one of `on`.
fn loop_reaches(strip: StripId, p: &PluginSlot, on: &BTreeSet<StripId>) -> bool {
    let goes =
        |l: &LoopRow| !l.layers.is_empty() && goes_to(strip, l).is_some_and(|to| on.contains(&to));
    !p.bypass
        && p.looper
            .as_deref()
            .is_some_and(|x| x.loops.iter().any(goes))
}

/// The strips `from`, and every strip whose sound or key reaches one of them.
/// A send that is off and a plug-in that is bypassed carry nothing.
fn upstream(m: &Mixer, from: impl IntoIterator<Item = StripId>) -> BTreeSet<StripId> {
    let mut into: BTreeMap<StripId, Vec<StripId>> = BTreeMap::new();
    for (a, b, kind) in routing_edges(m) {
        let live = match kind {
            EdgeKind::Output => true,
            EdgeKind::Send(i) => m
                .strip(a)
                .is_ok_and(|s| s.sends.get(i).is_some_and(|x| x.enabled)),
            EdgeKind::Sidechain(id) => m
                .strip(b)
                .is_ok_and(|s| s.chain().any(|p| p.id == id && !p.bypass)),
            // It brings that loop and nothing else of its channel: see
            // [`Heard::loopers`].
            EdgeKind::Loop(..) => false,
        };
        if live {
            into.entry(b).or_default().push(a);
        }
    }
    let mut found = BTreeSet::new();
    let mut open: Vec<StripId> = from.into_iter().collect();
    while let Some(s) = open.pop() {
        if found.insert(s) {
            open.extend(into.get(&s).into_iter().flatten());
        }
    }
    found
}

/// The plug-ins of `strips` that listen to another channel, and that channel.
fn sidechains<'a>(
    m: &'a Mixer,
    strips: &'a BTreeSet<StripId>,
) -> impl Iterator<Item = (StripId, &'a PluginSlot, StripId)> {
    strips
        .iter()
        .filter_map(|s| m.strip(*s).ok())
        .flat_map(|s| s.chain().map(|p| (s.id, p)))
        .filter(|(_, p)| !p.bypass)
        .filter_map(|(s, p)| Some((s, p, p.sidechain?)))
}

/// The channel that the notes for `strip` go to: an instrument's extra output
/// gets them through its main one.
fn fed_through(m: &Mixer, strip: StripId) -> StripId {
    match m.strip(strip).map(|s| s.kind) {
        Ok(StripKind::InstrumentOutput(d, _)) => {
            m.find_kind(StripKind::Instrument(d)).unwrap_or(strip)
        }
        _ => strip,
    }
}

/// Whether `body` is a sound by itself.
fn sounds(body: &EventBody) -> bool {
    matches!(body, EventBody::Note { .. } | EventBody::AudioRegion { .. })
}

/// How many of the chosen regions and references of `part` sound.
fn sounding(doc: &Document, part: &Part, flat: &[ResolvedEvent]) -> usize {
    let Some(chosen) = &part.regions else {
        return 0;
    };
    let ours = flat
        .iter()
        .filter(|ev| sounds(&ev.body) && in_part(doc, part, ev));
    let region = |ev: &ResolvedEvent| {
        let top = ev.path.first()?.event;
        if chosen.contains(&top) {
            return Some(top);
        }
        doc.event(top).ok()?.0.region
    };
    let all: BTreeSet<EventId> = ours.filter_map(region).collect();
    all.len()
}

/// How many frames longer than the longest tail a render listens, to tell a
/// tail that is cut from one that ended: longer than most echoes take to
/// repeat.
fn look(rate: f64) -> u64 {
    (2.0 * rate).round() as u64
}

/// What each of `parts` takes and hears, each by itself: whether the others
/// are bounced, or its own track is muted, changes nothing.
fn hear(
    doc: &Document,
    seq: SeqId,
    parts: &[Part],
    tail_cap: u64,
) -> Result<Vec<Heard>, ModelError> {
    let play = |parts: &[Part]| -> Result<Rc<Played>, ModelError> {
        let doc = audible_copy(doc, seq, parts);
        let flat = flatten(&doc, seq, None, &ViewFilter::default())?.collect();
        Ok(Rc::new(Played { doc, flat }))
    };
    // A track that is not muted is no different in any copy.
    let all = play(&[])?;
    let s = doc.sequence(seq)?;
    let rate = f64::from(doc.settings().format.sample_rate);
    let table = TempoTable::build(&s.tempo, -s.start_offset, rate);
    let cap = tail_cap.saturating_add(look(rate));
    let mut out = Vec::with_capacity(parts.len());
    for chosen in parts {
        let muted = doc.lane(seq, chosen.lane).is_ok_and(|l| l.mute);
        let played = if muted {
            play(std::slice::from_ref(chosen))?
        } else {
            Rc::clone(&all)
        };
        let (d, flat) = (&played.doc, &played.flat);
        let part = with_overlaps(d, seq, chosen, flat);
        let count = |p: &Part| p.regions.as_ref().map_or(0, BTreeSet::len);
        let taken = taken(d, seq, &part, flat);
        let own: BTreeSet<StripId> = taken.channels.iter().map(|c| c.strip).collect();
        let m = d.mixer();
        let last = taken.span.map(|(_, last)| last);
        let end = match last {
            Some(last) => window(&table, last, seq_length(d, seq)?, cap).play_end,
            None => Tick::MAX,
        };
        // The track may be gone when it lands.
        let lane = d.lane(seq, part.lane);
        let keys = upstream(m, sidechains(m, &own).map(|(.., from)| from));
        let brings = |s: &&Strip| s.chain().any(|p| loop_reaches(s.id, p, &keys));
        let others = m.strips().values().filter(|s| !keys.contains(&s.id));
        out.push(Heard {
            loopers: others.filter(brings).map(|s| s.id).collect(),
            sounding: sounding(d, &part, flat),
            plays_on: lane.is_ok_and(|l| part_plays_on(d, l, &part, flat)),
            end,
            added: count(&part).saturating_sub(count(chosen)),
            loose: loose_notes_overlap(d, seq, &part, flat),
            keys,
            part,
            taken,
            own,
            played,
        });
    }
    Ok(out)
}

impl Heard {
    fn doc(&self) -> &Document {
        &self.played.doc
    }

    /// How many of its regions sound. None: it is a whole track.
    fn regions(&self) -> Option<usize> {
        self.part.regions.as_ref().map(|_| self.sounding)
    }

    /// The channels whose notes and audio it hears: its own, and the keys.
    fn fed(&self) -> (BTreeSet<StripId>, BTreeSet<StripId>) {
        let m = self.doc().mixer();
        let through = |s: &BTreeSet<StripId>| s.iter().map(|s| fed_through(m, *s)).collect();
        (through(&self.own), through(&self.keys))
    }

    /// The events that shape its sound, in play order. The moves of its own
    /// faders, pans and sends do not: they are copied when it lands. Nor does
    /// what starts after its end, but for the point each control moves to.
    fn events(&self) -> Vec<&ResolvedEvent> {
        let doc = self.doc();
        let (own, keys) = self.fed();
        let only = PlayOnly {
            parts: vec![self.part.clone()],
            strips: own.difference(&keys).copied().collect(),
        };
        // One lookup for each source and each control, not for each event.
        let mut strips = BTreeMap::new();
        let mut targets = BTreeMap::new();
        let mut reaches = |ev: &ResolvedEvent| match ev.body {
            EventBody::Automation { target, .. } => *targets
                .entry(target)
                .or_insert_with(|| self.hears_target(target)),
            EventBody::Text { .. } => false,
            _ => {
                let strip = *strips
                    .entry((ev.dest, ev.audio_out))
                    .or_insert_with(|| strip_of_event(doc, ev));
                strip.is_some_and(|s| own.contains(&s) || keys.contains(&s)) && only.keeps(doc, ev)
            }
        };
        let mut next = BTreeSet::new();
        let mut in_time = |ev: &ResolvedEvent| match ev.body {
            _ if ev.tick <= self.end => true,
            EventBody::Automation { target, .. } => next.insert(target),
            _ => false,
        };
        let all = self.played.flat.iter();
        all.filter(|ev| reaches(ev) && in_time(ev)).collect()
    }

    /// Whether automation of `target` changes its sound.
    fn hears_target(&self, target: AutomationTarget) -> bool {
        use AutomationTarget as T;
        let doc = self.doc();
        let plays = |dest| {
            let (own, keys) = self.fed();
            strip_for(doc, Some(dest), None).is_some_and(|s| own.contains(&s) || keys.contains(&s))
        };
        match target {
            // A key is heard after its fader.
            T::StripFader(s) | T::StripPan(s) => self.keys.contains(&s),
            T::StripMute(s) => self.keys.contains(&s) || self.loopers.contains(&s),
            T::SendLevel(s, i) => {
                let sends = doc.mixer().strip(s).map(|x| &x.sends);
                let send = sends.ok().and_then(|x| x.get(usize::from(i.0)));
                self.keys.contains(&s) && send.is_some_and(|x| self.hears_send(x))
            }
            // A solo anywhere can silence a key.
            T::StripSolo(_) => !self.keys.is_empty(),
            T::VcaFader(v) => doc
                .mixer()
                .vca(v)
                .is_ok_and(|v| v.members.iter().any(|s| self.keys.contains(s))),
            T::VelocityScale(dest) => plays(dest),
            T::PluginParam(slot, _) => match doc.find_slot(slot) {
                Some(SlotOwner::Insert(s, _) | SlotOwner::Eq(s)) => {
                    self.own.contains(&s) || self.keys.contains(&s)
                }
                Some(SlotOwner::Instrument(dest)) => plays(dest),
                None => false,
            },
        }
    }

    /// Whether what `send` of a key carries comes to it.
    fn hears_send(&self, send: &AuxSend) -> bool {
        send.enabled && (self.keys.contains(&send.target) || self.own.contains(&send.target))
    }

    /// The instruments that play into it.
    fn instruments(&self) -> impl Iterator<Item = &Destination> {
        let (own, keys) = self.fed();
        let doc = self.doc();
        doc.instruments().values().filter(move |d| {
            strip_for(doc, Some(d.id), None).is_some_and(|s| own.contains(&s) || keys.contains(&s))
        })
    }

    /// The channels it hears, its own and the keys, each once.
    fn strips(&self) -> impl Iterator<Item = &Strip> {
        let m = self.doc().mixer();
        self.own
            .union(&self.keys)
            .filter_map(move |s| m.strip(*s).ok())
    }

    /// The plug-ins and files it needs and `gone` has.
    fn missing(&self, seq: SeqId, gone: &Gone<'_>) -> Missing {
        let mut slots = Vec::new();
        let mut slot = |p: &PluginSlot| {
            if !p.bypass && gone.slots.contains(&p.id) {
                slots.push(p.id);
            }
        };
        for d in self.instruments() {
            if let DestKind::PluginInstrument { slot: p } = &d.kind {
                slot(p);
            }
        }
        for s in self.strips() {
            s.chain().for_each(&mut slot);
        }
        let mut files: BTreeSet<MediaId> = BTreeSet::new();
        for ev in self.events() {
            if let EventBody::AudioRegion { media, .. } = ev.body
                && gone.media.contains_key(&media)
            {
                files.insert(media);
            }
        }
        // The loops that the keys play with the song.
        let lost = lost(gone.media);
        let m = self.doc().mixer();
        for s in self.keys.union(&self.loopers) {
            let slots = m.strip(*s).into_iter().flat_map(Strip::chain);
            let sets = slots
                .filter(|p| !p.bypass)
                .filter_map(|p| p.looper.as_deref());
            for x in sets.filter(|x| x.with_song && x.seq == seq) {
                let heard = x.loops.iter().enumerate().filter(|(i, l)| {
                    x.starts(*i) && goes_to(*s, l).is_some_and(|to| self.keys.contains(&to))
                });
                let layers = heard.flat_map(|(_, l)| l.layers.iter().take(usize::from(l.shown)));
                files.extend(layers.map(|l| l.media).filter(|m| lost.contains(m)));
            }
        }
        Missing { slots, files }
    }

    /// What is missing when that is all that would sound by itself: the
    /// instruments and files of its notes and audio.
    fn silenced_by(&self, seq: SeqId, gone: &Gone<'_>) -> Option<Missing> {
        let doc = self.doc();
        let mut all = Missing::default();
        let instrument = |dest: Option<DestId>| {
            let kind = &doc.instruments().get(&dest?)?.kind;
            match kind {
                DestKind::PluginInstrument { slot }
                    if !slot.bypass && gone.slots.contains(&slot.id) =>
                {
                    Some(slot.id)
                }
                _ => None,
            }
        };
        // Such effects may play with no note.
        let lane = doc.lane(seq, self.part.lane).ok();
        if let Some(l) = lane.filter(|l| plays_on_between_regions(l)) {
            all.slots.push(instrument(l.midi_dest)?);
        }
        let ours = |ev: &&ResolvedEvent| {
            sounds(&ev.body) && in_part(doc, &self.part, ev) && strip_of_event(doc, ev).is_some()
        };
        for ev in self.played.flat.iter().filter(ours) {
            if let EventBody::AudioRegion { media, .. } = ev.body {
                gone.media.get(&media)?;
                all.files.insert(media);
            } else {
                let slot = instrument(ev.dest)?;
                if !all.slots.contains(&slot) {
                    all.slots.push(slot);
                }
            }
        }
        Some(all)
    }
}

/// Plug-ins and files that are not there.
#[derive(Default, PartialEq)]
struct Missing {
    /// The instruments first, then each channel's.
    slots: Vec<PluginInstanceId>,
    files: BTreeSet<MediaId>,
}

impl Missing {
    fn names(&self, doc: &Document) -> Vec<String> {
        let slots = self.slots.iter().filter_map(|id| doc.plugin_slot(*id));
        let files = self.files.iter().filter_map(|m| doc.media().get(m));
        slots
            .map(|p| p.plugin.name.clone())
            .chain(files.map(|m| m.name.clone()))
            .collect()
    }
}

/// The channels of one part that only one pass can take: an audio path or an
/// instrument with all its outputs, which get the same notes.
struct Unit {
    /// Its part's index.
    part: usize,
    lane: LaneId,
    /// The part's track is muted.
    muted: bool,
    strips: BTreeSet<StripId>,
    /// The tracks other than the part's that sound here.
    others: BTreeSet<LaneId>,
    /// In a pass that takes it, some of what the song plays here is not heard.
    partial: bool,
    /// Those of `strips` that loops play through, which such a pass does not
    /// play. One with an output of its own plays on.
    loops: BTreeSet<StripId>,
    /// Those with any loops: none is in the new file.
    loopers: BTreeSet<StripId>,
    /// All that keys `strips`.
    keys: BTreeSet<StripId>,
}

impl Unit {
    /// Whether one of `keys` is a channel that is not whole when this is taken.
    fn cuts(&self, keys: &BTreeSet<StripId>) -> bool {
        let cut = |s: &StripId| self.partial || self.loops.contains(s);
        self.strips.iter().any(|s| keys.contains(s) && cut(s))
    }
}

/// Whether two units can be taken in one pass:
/// - none carries the other's track, whose notes would play on both;
/// - no muted track, which is heard there, can key another track's channel;
/// - none is a key of the other that would be heard only in part.
fn share(a: &Unit, b: &Unit) -> bool {
    (a.part == b.part || !(a.muted || b.muted))
        && !a.others.contains(&b.lane)
        && !b.others.contains(&a.lane)
        && !a.cuts(&b.keys)
        && !b.cuts(&a.keys)
}

/// The loopers on `strip` that hold loops.
fn loopers(m: &Mixer, strip: StripId) -> impl Iterator<Item = &PluginSlot> {
    let slots = m.strip(strip).into_iter().flat_map(|s| s.chain());
    slots.filter(|p| p.looper.as_deref().is_some_and(|l| !l.is_empty()))
}

/// The units of `parts`, in order.
fn units(doc: &Document, seq: SeqId, parts: &[Heard]) -> Vec<Unit> {
    let m = doc.mixer();
    let mut out: Vec<Unit> = Vec::new();
    for (i, h) in parts.iter().enumerate() {
        let lane = h.part.lane;
        let muted = doc.lane(seq, lane).is_ok_and(|l| l.mute);
        // Where something plays that is not in the part.
        let mut rest: BTreeSet<StripId> = BTreeSet::new();
        for ev in h.played.flat.iter().filter(|ev| sounds(&ev.body)) {
            if !in_part(h.doc(), &h.part, ev) {
                rest.extend(strip_of_event(h.doc(), ev));
            }
        }
        let mut main = None;
        for c in &h.taken.channels {
            // The outputs of an instrument follow it.
            let through = fed_through(m, c.strip);
            if main != Some(through) {
                main = Some(through);
                out.push(Unit {
                    part: i,
                    lane,
                    muted,
                    strips: BTreeSet::new(),
                    others: c.others.clone(),
                    partial: !c.others.is_empty() || rest.contains(&through),
                    loops: BTreeSet::new(),
                    loopers: BTreeSet::new(),
                    keys: BTreeSet::new(),
                });
            }
            if let Some(u) = out.last_mut() {
                u.strips.insert(c.strip);
                // A bypassed looper is silent in the song too.
                let own = BTreeSet::from([c.strip]);
                if loopers(m, c.strip).any(|p| loop_reaches(c.strip, p, &own)) {
                    u.loops.insert(c.strip);
                }
                if loopers(m, c.strip).any(|p| !p.bypass) {
                    u.loopers.insert(c.strip);
                }
            }
        }
    }
    for u in &mut out {
        u.keys = upstream(m, sidechains(m, &u.strips).map(|(.., from)| from));
    }
    out
}

/// `doc` without the loops that play through `strips`. One with an output of
/// its own stays, as a key may hear it, if the song plays it.
fn without_loops(
    mut doc: Document,
    strips: impl IntoIterator<Item = StripId>,
) -> Result<Document, ModelError> {
    for strip in strips {
        // Without Loop 1 it would be the turn of Loop 2.
        let goes = |x: &LoopSet| {
            let goes = |i: usize, l: &LoopRow| l.output.is_none() || !x.starts(i);
            let [one, two] = &x.loops;
            [goes(0, one), goes(1, two)]
        };
        let slots = loopers(doc.mixer(), strip);
        let slots = slots.filter_map(|p| Some((p.id, goes(p.looper.as_deref()?))));
        for (slot, loops) in slots.collect::<Vec<_>>() {
            let clear = LooperCmd::Clear { slot, loops };
            doc = apply(&doc, &Command::Looper(clear))?.doc;
        }
    }
    Ok(doc)
}

/// The renders for `parts`: each unit goes in the first pass it can share.
fn passes(doc: &Document, seq: SeqId, parts: &[Heard]) -> Result<Vec<Pass>, ModelError> {
    let mut groups: Vec<Vec<Unit>> = Vec::new();
    for u in units(doc, seq, parts) {
        match groups.iter_mut().find(|g| g.iter().all(|x| share(x, &u))) {
            Some(g) => g.push(u),
            None => groups.push(vec![u]),
        }
    }
    let pass = |g: Vec<Unit>| {
        let of: BTreeSet<usize> = g.iter().map(|u| u.part).collect();
        let of: Vec<Part> = of
            .iter()
            .filter_map(|i| Some(parts.get(*i)?.part.clone()))
            .collect();
        let strips: Vec<(usize, StripId)> = g
            .iter()
            .flat_map(|u| u.strips.iter().map(|s| (u.part, *s)))
            .collect();
        let doc = audible_copy(doc, seq, &of);
        Ok(Pass {
            doc: without_loops(doc, strips.iter().map(|(_, s)| *s))?,
            parts: of,
            strips,
        })
    };
    groups.into_iter().map(pass).collect()
}

/// "A", "A and B", "A, B and C".
pub(crate) fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// `names`, each once, in order.
pub(crate) fn once(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    names
        .into_iter()
        .filter(|n| seen.insert(n.clone()))
        .collect()
}

pub(crate) fn track_name(doc: &Document, seq: SeqId, lane: LaneId) -> String {
    match doc.lane(seq, lane) {
        Ok(l) if !l.name.trim().is_empty() => l.name.clone(),
        _ => "Track".into(),
    }
}

/// The parts `r` names, from the top track down.
fn chosen(doc: &Document, r: &InPlaceRequestRow) -> Result<Vec<Part>, VizError> {
    let seq = SeqId(r.seq);
    let mut regions: BTreeMap<LaneId, BTreeSet<EventId>> = BTreeMap::new();
    for id in r.regions.iter().map(|id| EventId(*id)) {
        let (e, at) = doc.event(id)?;
        let region = matches!(
            e.body,
            EventBody::MidiRegion { .. }
                | EventBody::AudioRegion { .. }
                | EventBody::Reference { .. }
        );
        if at.seq != seq || !region {
            return Err(VizError::Model {
                message: format!("{id} is no region of this sequence"),
            });
        }
        regions.entry(at.lane).or_default().insert(id);
    }
    let mut lanes: BTreeSet<LaneId> = BTreeSet::new();
    if r.regions.is_empty() {
        for lane in r.lanes.iter().map(|l| LaneId(*l)) {
            lanes.insert(doc.lane(seq, lane)?.id);
        }
    }
    let parts = doc.sequence(seq)?.lanes.iter().filter_map(|l| {
        let regions = regions.remove(&l.id);
        (regions.is_some() || lanes.contains(&l.id)).then_some(Part {
            lane: l.id,
            regions,
        })
    });
    Ok(parts.collect())
}

/// The chosen parts that have something to play.
struct Ready {
    parts: Vec<Heard>,
    /// The others.
    silent: Vec<Silent>,
}

/// A chosen part that has nothing to play.
struct Silent {
    track: String,
    /// How many regions of it are chosen. None: all of the track.
    regions: Option<usize>,
}

/// "Pad" and "has", or "The chosen regions of Pad" and "have": the track may
/// well play elsewhere.
fn nothing_to_play(silent: &[Silent]) -> (String, &'static str) {
    let tracks: Vec<String> = silent.iter().map(|s| s.track.clone()).collect();
    let tracks = listed(&tracks);
    let (what, count) = match silent.iter().map(|s| s.regions).sum::<Option<usize>>() {
        None => (tracks, silent.len()),
        Some(1) => (format!("The chosen region of {tracks}"), 1),
        Some(n) => (format!("The chosen regions of {tracks}"), n),
    };
    (what, if count == 1 { "has" } else { "have" })
}

/// What `r` chooses, or why it cannot be bounced.
fn ready(
    doc: &Document,
    r: &InPlaceRequestRow,
    gone: &Gone<'_>,
    tail_cap: u64,
) -> Result<Result<Ready, String>, VizError> {
    let seq = SeqId(r.seq);
    let chosen = chosen(doc, r)?;
    if chosen.is_empty() {
        return Ok(Err("Choose a track or some regions to bounce.".into()));
    }
    // The command refuses this too: here it is known before anything renders.
    for p in chosen.iter().filter(|p| p.regions.is_some()) {
        if let Err(e) = refuse_locked(doc, seq, p.lane) {
            return Ok(Err(e.to_string()));
        }
    }
    let heard = hear(doc, seq, &chosen, tail_cap)?;
    for h in &heard {
        let name = track_name(doc, seq, h.part.lane);
        if !h.taken.external.is_empty() {
            return Ok(Err(format!(
                "{name} plays an external instrument. Use Track Synth… to record it."
            )));
        }
        if h.part.regions.is_none() {
            continue;
        }
        if h.plays_on {
            return Ok(Err(format!(
                "{name}'s MIDI effects play on between regions. Bounce the whole track."
            )));
        }
        if h.loose {
            return Ok(Err(format!(
                "{name}'s MIDI effects also hear notes outside the regions. Bounce the whole track."
            )));
        }
    }
    let (parts, silent): (Vec<Heard>, Vec<Heard>) =
        heard.into_iter().partition(|h| h.taken.span.is_some());
    let silent: Vec<Silent> = silent
        .iter()
        .map(|h| Silent {
            track: track_name(doc, seq, h.part.lane),
            regions: h.part.regions.as_ref().map(BTreeSet::len),
        })
        .collect();
    if parts.is_empty() {
        let (what, have) = nothing_to_play(&silent);
        return Ok(Err(format!("{what} {have} nothing to play.")));
    }
    // One that plays is reason enough to ask.
    let without = parts.iter().map(|h| h.silenced_by(seq, gone));
    if let Some(all) = without.collect::<Option<Vec<Missing>>>() {
        let tracks: Vec<String> = parts
            .iter()
            .map(|h| track_name(doc, seq, h.part.lane))
            .collect();
        let missing = once(all.iter().flat_map(|m| m.names(doc)));
        let are = if missing.len() == 1 { "is" } else { "are" };
        return Ok(Err(format!(
            "{} cannot be bounced: {} {are} missing.",
            listed(&tracks),
            listed(&missing)
        )));
    }
    Ok(Ok(Ready { parts, silent }))
}

/// What a bounce of `r` would do, when nothing else is in its way. A tail
/// lasts at most `tail_cap` frames.
pub(crate) fn check(
    doc: &Document,
    r: &InPlaceRequestRow,
    gone: &Gone<'_>,
    tail_cap: u64,
) -> Result<InPlaceCheckRow, VizError> {
    let seq = SeqId(r.seq);
    let ready = match ready(doc, r, gone, tail_cap)? {
        Ok(ready) => ready,
        Err(why) => return Ok(refused(why)),
    };
    Ok(InPlaceCheckRow {
        refusal: None,
        question: question(doc, seq, &ready.parts, gone),
        will: will(doc, seq, &ready.parts),
        notes: notes(doc, seq, &ready),
    })
}

/// How `r` is rendered. The refusals are those of [`check`].
pub(crate) fn plan(
    doc: &Document,
    r: &InPlaceRequestRow,
    gone: &Gone<'_>,
    tail_cap: u64,
) -> Result<InPlacePlan, VizError> {
    let seq = SeqId(r.seq);
    let ready = ready(doc, r, gone, tail_cap)?.map_err(|message| VizError::Model { message })?;
    let passes = passes(doc, seq, &ready.parts)?;
    let regions = ready.parts.iter().map(Heard::regions).collect();
    let parts: Vec<Part> = ready.parts.into_iter().map(|h| h.part).collect();
    let rate = doc.settings().format.sample_rate;
    Ok(InPlacePlan {
        seq,
        depends: depends(doc, seq, &parts, rate, tail_cap, gone),
        parts,
        regions,
        passes,
        rate,
        tail_cap,
    })
}

/// "Reverb X is missing. Bounce Pad without it?"
fn question(doc: &Document, seq: SeqId, parts: &[Heard], gone: &Gone<'_>) -> Option<String> {
    let mut missing = Vec::new();
    let mut tracks = Vec::new();
    for h in parts {
        let names = h.missing(seq, gone).names(doc);
        if !names.is_empty() {
            missing.extend(names);
            tracks.push(track_name(doc, seq, h.part.lane));
        }
    }
    let missing = once(missing);
    let (are, them) = match missing.len() {
        0 => return None,
        1 => ("is", "it"),
        _ => ("are", "them"),
    };
    Some(format!(
        "{} {are} missing. Bounce {} without {them}?",
        listed(&missing),
        listed(&tracks)
    ))
}

/// A line for each source. How many of an instrument's outputs sound is known
/// only when they are rendered.
fn will(doc: &Document, seq: SeqId, parts: &[Heard]) -> Vec<ChangeItemRow> {
    let channels = |h: &Heard| -> Vec<(LaneId, StripId)> {
        let channels = h.taken.channels.iter();
        channels.map(|c| (h.part.lane, c.strip)).collect()
    };
    let wanted: Vec<_> = parts.iter().flat_map(channels).collect();
    let mut names = bounced_names(doc, seq, &wanted).into_iter();
    let line = |h: &Heard| {
        let count = h.taken.channels.len();
        let new: Vec<String> = names.by_ref().take(count).collect();
        let to = match new.as_slice() {
            [one] => format!("a new track \"{}\"", shown_name(one)),
            _ => format!("a new track for each of its {count} channels that sounds"),
        };
        let what = match h.regions() {
            None => String::new(),
            Some(1) => "1 region ".into(),
            Some(n) => format!("{n} regions "),
        };
        let name = track_name(doc, seq, h.part.lane);
        // Who is asked may not see it.
        let hidden = doc.lane(seq, h.part.lane).is_ok_and(|l| l.hidden);
        let hidden = if hidden { ", hidden" } else { "" };
        ChangeItemRow {
            thing: format!("Track {}{hidden}", shown_name(&name)),
            change: format!("{what}bounced to {to}, then muted"),
            composers_work: true,
        }
    };
    parts.iter().map(line).collect()
}

fn notes(doc: &Document, seq: SeqId, ready: &Ready) -> Vec<String> {
    let m = doc.mixer();
    let mut out = Vec::new();
    match ready.parts.iter().map(|h| h.added).sum() {
        0 => {}
        1 => out.push("1 region that overlaps the chosen ones is bounced with them.".into()),
        n => out.push(format!(
            "{n} regions that overlap the chosen ones are bounced with them."
        )),
    }
    let units = units(doc, seq, &ready.parts);
    let own = units.iter().flat_map(|u| &u.loopers);
    out.extend(own.map(|s| {
        format!(
            "The loops on {} are left out. Use To Track in the looper.",
            strip_name(doc, *s)
        )
    }));
    // No pass can take one output of an instrument and leave another whole.
    for u in &units {
        for (on, p, from) in sidechains(m, &u.strips) {
            if u.cuts(&upstream(m, [from])) {
                // Or a bus that one of them plays into.
                let has = if u.strips.contains(&from) {
                    "has"
                } else {
                    "carries"
                };
                out.push(format!(
                    "{}: {} listens to {}, which {has} the same instrument. It hears only what is bounced.",
                    strip_name(doc, on),
                    p.plugin.name,
                    strip_name(doc, from)
                ));
            }
        }
    }
    let taken = |h: &Heard| -> Vec<(LaneId, StripId)> {
        let channels = h.taken.channels.iter();
        channels.map(|c| (h.part.lane, c.strip)).collect()
    };
    let taken: Vec<_> = ready.parts.iter().flat_map(taken).collect();
    let names = bounced_names(doc, seq, &taken);
    let new: Vec<_> = taken.iter().map(|(_, s)| *s).zip(names).collect();
    out.extend(solo_notes(doc, seq, &new));
    out.extend(ready.silent.iter().map(|s| {
        let (what, have) = nothing_to_play(std::slice::from_ref(s));
        let are = if have == "has" { "is" } else { "are" };
        format!("{what} {have} nothing to play and {are} left out.")
    }));
    once(out)
}

#[cfg(test)]
mod tests;
