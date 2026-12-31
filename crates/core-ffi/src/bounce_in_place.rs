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
use crate::error::VizError;
use crate::loops_out::lost;
use crate::media::OfflineReasonRow;
use core_engine::schedule::PlayOnly;
use core_model::automation::{AutomationMode, AutomationTarget};
use core_model::command::bounce::bounced_names;
use core_model::command::looper::LooperCmd;
use core_model::command::{Command, apply};
use core_model::document::{DestKind, Destination, Document, SlotOwner};
use core_model::error::ModelError;
use core_model::event::EventBody;
use core_model::ids::{EventId, LaneId, MediaId, PluginInstanceId, SeqId, StripId, VcaId};
use core_model::input_fx::InputFx;
use core_model::meter::MeterMap;
use core_model::mixer::{Mixer, PluginSlot, Strip, StripKind};
use core_model::mixer_rules::{EdgeKind, routing_edges};
use core_model::query::bounced::{
    Part, Taken, audible_copy, in_part, loose_notes_overlap, plays_on_between_regions,
    strip_of_event, taken, with_overlaps,
};
use core_model::query::routing::strip_for;
use core_model::query::{ResolvedEvent, flatten, seq_length};
use core_model::selection::ViewFilter;
use core_model::tempo::TempoMap;
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

mod files;
mod stale;

pub use files::Made;
pub(crate) use files::{Job, run};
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
    /// What it will do, one line for each source track.
    pub will: Vec<String>,
    /// What else to know.
    pub notes: Vec<String>,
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
    /// ignores, and without the loops on `strips`. Not for another pass.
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
    /// To compare with [`depends`] of the song when it lands.
    pub(crate) depends: Depends,
    /// The song's rate.
    pub(crate) rate: u32,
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
    /// Notes in no region change how the regions sound.
    loose: bool,
    played: Rc<Played>,
    taken: Taken,
    /// The channels taken.
    own: BTreeSet<StripId>,
    /// The channels that key those, and all that reaches them.
    keys: BTreeSet<StripId>,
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

/// What each of `parts` takes and hears, each by itself: whether the others
/// are bounced, or its own track is muted, changes nothing.
fn hear(doc: &Document, seq: SeqId, parts: &[Part]) -> Result<Vec<Heard>, ModelError> {
    let play = |parts: &[Part]| -> Result<Rc<Played>, ModelError> {
        let doc = audible_copy(doc, seq, parts);
        let flat = flatten(&doc, seq, None, &ViewFilter::default())?.collect();
        Ok(Rc::new(Played { doc, flat }))
    };
    // A track that is not muted is no different in any copy.
    let all = play(&[])?;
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
        out.push(Heard {
            added: count(&part).saturating_sub(count(chosen)),
            loose: loose_notes_overlap(d, seq, &part, flat),
            keys: upstream(m, sidechains(m, &own).map(|(.., from)| from)),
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

    /// The channels whose notes and audio it hears: its own, and the keys.
    fn fed(&self) -> (BTreeSet<StripId>, BTreeSet<StripId>) {
        let m = self.doc().mixer();
        let through = |s: &BTreeSet<StripId>| s.iter().map(|s| fed_through(m, *s)).collect();
        (through(&self.own), through(&self.keys))
    }

    /// The events that shape its sound, in play order. The moves of its own
    /// faders, pans and sends do not: they are copied when it lands.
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
        self.played.flat.iter().filter(|ev| reaches(ev)).collect()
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
            T::StripFader(s) | T::StripPan(s) | T::StripMute(s) | T::SendLevel(s, _) => {
                self.keys.contains(&s)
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

    /// The names of the plug-ins and files it needs and `gone` has.
    fn missing(&self, seq: SeqId, gone: &Gone<'_>) -> Vec<String> {
        let doc = self.doc();
        let mut names = Vec::new();
        let mut slot = |p: &PluginSlot| {
            if !p.bypass && gone.slots.contains(&p.id) {
                names.push(p.plugin.name.clone());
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
        // The loops that a key plays with the song.
        let lost = lost(gone.media);
        for s in self.strips().filter(|s| self.keys.contains(&s.id)) {
            let sets = s.chain().filter(|p| !p.bypass);
            let sets = sets.filter_map(|p| p.looper.as_deref());
            for l in sets
                .filter(|x| x.with_song && x.seq == seq)
                .flat_map(|x| &x.loops)
                .filter(|l| l.on)
            {
                let heard = l.layers.iter().take(usize::from(l.shown));
                files.extend(heard.map(|l| l.media).filter(|m| lost.contains(m)));
            }
        }
        let media = files.iter().filter_map(|m| doc.media().get(m));
        names.extend(media.map(|m| m.name.clone()));
        names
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
    /// Those of `strips` with loops, which such a pass does not play.
    loops: BTreeSet<StripId>,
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
                    keys: BTreeSet::new(),
                });
            }
            if let Some(u) = out.last_mut() {
                u.strips.insert(c.strip);
                if loopers(m, c.strip).next().is_some() {
                    u.loops.insert(c.strip);
                }
            }
        }
    }
    for u in &mut out {
        u.keys = upstream(m, sidechains(m, &u.strips).map(|(.., from)| from));
    }
    out
}

/// `doc` with no loops on `strips`.
fn without_loops(
    mut doc: Document,
    strips: impl IntoIterator<Item = StripId>,
) -> Result<Document, ModelError> {
    for strip in strips {
        let slots: Vec<_> = loopers(doc.mixer(), strip).map(|p| p.id).collect();
        for slot in slots {
            let clear = LooperCmd::Clear {
                slot,
                loops: [true, true],
            };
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
fn once(names: impl IntoIterator<Item = String>) -> Vec<String> {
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
    /// The other chosen tracks.
    silent: Vec<String>,
}

/// What `r` chooses, or why it cannot be bounced.
fn ready(doc: &Document, r: &InPlaceRequestRow) -> Result<Result<Ready, String>, VizError> {
    let seq = SeqId(r.seq);
    let chosen = chosen(doc, r)?;
    if chosen.is_empty() {
        return Ok(Err("Choose a track or some regions to bounce.".into()));
    }
    let heard = hear(doc, seq, &chosen)?;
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
        if doc
            .lane(seq, h.part.lane)
            .is_ok_and(plays_on_between_regions)
        {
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
    let silent: Vec<String> = silent
        .iter()
        .map(|h| track_name(doc, seq, h.part.lane))
        .collect();
    if parts.is_empty() {
        let have = if silent.len() == 1 { "has" } else { "have" };
        return Ok(Err(format!("{} {have} nothing to play.", listed(&silent))));
    }
    Ok(Ok(Ready { parts, silent }))
}

/// What a bounce of `r` would do, when nothing else is in its way.
pub(crate) fn check(
    doc: &Document,
    r: &InPlaceRequestRow,
    gone: &Gone<'_>,
) -> Result<InPlaceCheckRow, VizError> {
    let seq = SeqId(r.seq);
    let ready = match ready(doc, r)? {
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
pub(crate) fn plan(doc: &Document, r: &InPlaceRequestRow) -> Result<InPlacePlan, VizError> {
    let seq = SeqId(r.seq);
    let ready = ready(doc, r)?.map_err(|message| VizError::Model { message })?;
    let passes = passes(doc, seq, &ready.parts)?;
    let parts: Vec<Part> = ready.parts.into_iter().map(|h| h.part).collect();
    let rate = doc.settings().format.sample_rate;
    Ok(InPlacePlan {
        seq,
        depends: depends(doc, seq, &parts, rate),
        parts,
        passes,
        rate,
    })
}

/// "Reverb X is missing. Bounce Pad without it?"
fn question(doc: &Document, seq: SeqId, parts: &[Heard], gone: &Gone<'_>) -> Option<String> {
    let mut missing = Vec::new();
    let mut tracks = Vec::new();
    for h in parts {
        let names = h.missing(seq, gone);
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
fn will(doc: &Document, seq: SeqId, parts: &[Heard]) -> Vec<String> {
    let channels = |h: &Heard| -> Vec<(LaneId, StripId)> {
        let channels = h.taken.channels.iter();
        channels.map(|c| (h.part.lane, c.strip)).collect()
    };
    let wanted: Vec<_> = parts.iter().flat_map(channels).collect();
    let mut names = bounced_names(doc, seq, &wanted).into_iter();
    let line = |h: &Heard| {
        let count = h.taken.channels.len();
        let new: Vec<String> = names.by_ref().take(count).collect();
        let new = match new.as_slice() {
            [one] => one.clone(),
            _ => format!("a new track for each of its {count} channels that sounds"),
        };
        let name = track_name(doc, seq, h.part.lane);
        match h.part.regions.as_ref().map(BTreeSet::len) {
            None => format!("{name} becomes {new}, and is muted."),
            Some(1) => format!("{name}: 1 region becomes {new}, and is muted."),
            Some(n) => format!("{name}: {n} regions become {new}, and are muted."),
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
    // A bypassed looper is silent in the song too.
    let own = units.iter().flat_map(|u| &u.loops);
    let own = own.filter(|s| loopers(m, **s).any(|p| !p.bypass));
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
                out.push(format!(
                    "{}: {} listens to {}, which has the same instrument. It hears only what is bounced.",
                    strip_name(doc, on),
                    p.plugin.name,
                    strip_name(doc, from)
                ));
            }
        }
    }
    out.extend(
        ready
            .silent
            .iter()
            .map(|n| format!("{n} has nothing to play and is left out.")),
    );
    once(out)
}

/// Everything a render's sound depends on; compared again before landing.
/// Not what is copied when it lands: the sources' own faders, pans, sends,
/// names, colours, mutes and solos.
#[derive(PartialEq)]
pub(crate) struct Depends {
    rate: u32,
    /// Tempo, meter and pickup. None: the sequence is gone.
    song: Option<(TempoMap, MeterMap, Tick)>,
    parts: Vec<PartSound>,
}

/// What one part's sound depends on.
#[derive(PartialEq)]
struct PartSound {
    /// With the regions that overlap it now.
    part: Part,
    loose: bool,
    /// The song's end, where MIDI effects play on to it.
    end: Option<Tick>,
    /// Each channel taken, with whether its automation is off.
    own: Vec<(StripId, bool, Vec<PluginSlot>)>,
    keys: Vec<Strip>,
    vcas: Vec<KeyVca>,
    instruments: Vec<Destination>,
    effects: Vec<(LaneId, Vec<InputFx>)>,
    events: Vec<ResolvedEvent>,
    files: Vec<File>,
}

/// What a VCA does to the keys in it.
#[derive(PartialEq)]
struct KeyVca {
    id: VcaId,
    keys: Vec<StripId>,
    gain_db: f64,
    mute: bool,
    automation_off: bool,
}

/// The audio of a media item: by its hash, else by its path.
#[derive(PartialEq)]
struct File {
    media: MediaId,
    audio: String,
    rate: u32,
    frames: u64,
}

/// What a render of `parts` at `rate` depends on in `doc`.
pub(crate) fn depends(doc: &Document, seq: SeqId, parts: &[Part], rate: u32) -> Depends {
    let song = doc.sequence(seq).ok();
    let song = song.map(|s| (s.tempo.clone(), s.meter.clone(), s.start_offset));
    let heard = hear(doc, seq, parts).unwrap_or_default();
    Depends {
        rate,
        song,
        parts: heard.iter().map(|h| h.sound(seq)).collect(),
    }
}

/// `p` without what is not heard.
fn plain(p: &PluginSlot) -> PluginSlot {
    PluginSlot {
        co_producer: false,
        ..p.clone()
    }
}

impl Heard {
    fn sound(&self, seq: SeqId) -> PartSound {
        let doc = self.doc();
        let m = doc.mixer();
        let off = |mode: AutomationMode| mode == AutomationMode::Off;
        let own = self.own.iter().filter_map(|s| m.strip(*s).ok());
        // The loops on them are left out.
        let own = own.map(|s| {
            let slots = s.chain().map(|p| PluginSlot {
                looper: None,
                ..plain(p)
            });
            (s.id, off(s.automation), slots.collect())
        });
        let keys: Vec<Strip> = self
            .keys
            .iter()
            .filter_map(|s| m.strip(*s).ok())
            .map(key_strip)
            .collect();
        let vcas = m.vcas().values().filter_map(|v| {
            let mut members: Vec<StripId> = v.members.iter().copied().collect();
            members.retain(|s| self.keys.contains(s));
            members.sort_unstable();
            (!members.is_empty()).then(|| KeyVca {
                id: v.id,
                keys: members,
                gain_db: v.gain_db,
                mute: v.mute,
                automation_off: off(v.automation),
            })
        });
        let instruments = self.instruments().map(|d| Destination {
            name: String::new(),
            kind: match &d.kind {
                DestKind::PluginInstrument { slot } => {
                    DestKind::PluginInstrument { slot: plain(slot) }
                }
                other => other.clone(),
            },
            ..d.clone()
        });
        let (effects, end) = self.effects(seq);
        let events: Vec<ResolvedEvent> = self.events().into_iter().cloned().collect();
        PartSound {
            part: self.part.clone(),
            loose: self.loose,
            end,
            own: own.collect(),
            vcas: vcas.collect(),
            instruments: instruments.collect(),
            effects,
            files: files(doc, &events, &keys),
            keys,
            events,
        }
    }

    /// The tracks' MIDI effects that play into it, and the song's end if any
    /// of them plays on until then.
    fn effects(&self, seq: SeqId) -> (Vec<(LaneId, Vec<InputFx>)>, Option<Tick>) {
        let doc = self.doc();
        let (own, keys) = self.fed();
        let hears = |lane: LaneId, dest| {
            strip_for(doc, dest, None)
                .is_some_and(|s| keys.contains(&s) || (own.contains(&s) && lane == self.part.lane))
        };
        let lanes = doc.sequence(seq).into_iter().flat_map(|s| &s.lanes);
        let lanes = lanes
            .filter(|l| !l.mute && !l.acts_on.is_input() && hears(l.id, l.midi_dest))
            .collect::<Vec<_>>();
        let on = |l: &&core_model::lane::Lane| {
            let fx: Vec<_> = l.input_fx.iter().filter(|f| !f.bypass).cloned().collect();
            (!fx.is_empty()).then_some((l.id, fx))
        };
        let plays_on = lanes.iter().any(|l| plays_on_between_regions(l));
        (
            lanes.iter().filter_map(on).collect(),
            plays_on.then(|| seq_length(doc, seq).ok()).flatten(),
        )
    }
}

/// Key channel `s` without what is not heard.
fn key_strip(s: &Strip) -> Strip {
    let mut key = s.clone();
    key.name.clear();
    key.colour = None;
    key.co_producer = false;
    key.eq = s.eq.as_ref().map(plain);
    key.inserts = s.inserts.iter().map(plain).collect();
    for x in key.sends.iter_mut() {
        x.co_producer = false;
    }
    if key.automation != AutomationMode::Off {
        key.automation = AutomationMode::Read;
    }
    key
}

/// The files that `events` and the loops on `keys` play.
fn files(doc: &Document, events: &[ResolvedEvent], keys: &[Strip]) -> Vec<File> {
    let regions = events.iter().filter_map(|ev| match ev.body {
        EventBody::AudioRegion { media, .. } => Some(media),
        _ => None,
    });
    let loops = keys
        .iter()
        .flat_map(|s| s.chain())
        .filter_map(|p| p.looper.as_deref())
        .flat_map(|x| x.loops.iter().flat_map(|l| &l.layers))
        .map(|l| l.media);
    let used: BTreeSet<MediaId> = regions.chain(loops).collect();
    let items = used.iter().filter_map(|m| doc.media().get(m));
    items
        .map(|m| File {
            media: m.id,
            audio: m.content_hash.clone().unwrap_or_else(|| m.path.clone()),
            rate: m.sample_rate,
            frames: m.length_frames,
        })
        .collect()
}

#[cfg(test)]
mod tests;
