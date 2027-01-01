//! What a render's sound depends on: compared before its file goes in the
//! song, which can be edited while it renders.

use super::stale::Stale;
use super::{Gone, Heard, Missing, hear, loop_reaches};
use core_model::automation::{AutomationMode, AutomationTarget};
use core_model::document::{DestKind, Destination, Document, SlotOwner};
use core_model::event::EventBody;
use core_model::ids::{LaneId, MediaId, SeqId, StripId, VcaId};
use core_model::input_fx::InputFx;
use core_model::meter::MeterMap;
use core_model::mixer::{AuxSend, Output, PluginSlot, Strip};
use core_model::query::ResolvedEvent;
use core_model::query::bounced::{Part, in_part, strip_of_event};
use core_model::query::routing::strip_for;
use core_model::tempo::TempoMap;
use core_model::time::Tick;
use std::collections::BTreeSet;

/// Everything a render's sound depends on; compared again before landing.
/// Not what is copied when it lands: the sources' own faders, pans, sends,
/// names, colours, mutes and solos.
#[derive(PartialEq)]
pub(crate) struct Depends {
    pub(super) rate: u32,
    /// Tempo, meter and pickup. None: the sequence is gone.
    pub(super) song: Option<(TempoMap, MeterMap, Tick)>,
    pub(super) parts: Vec<PartSound>,
}

/// Whose something in a part's sound is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Whose {
    /// The part's own.
    Source,
    /// This channel's, which keys it or plays into one that does.
    Key(StripId),
}

impl Depends {
    /// The channels each part is taken from.
    pub(crate) fn channels(&self) -> Vec<BTreeSet<StripId>> {
        let of = |p: &PartSound| p.own.iter().map(|x| x.0).collect();
        self.parts.iter().map(of).collect()
    }
}

/// What one part's sound depends on.
#[derive(PartialEq)]
pub(super) struct PartSound {
    /// With the regions that overlap it now.
    pub(super) part: Part,
    pub(super) loose: bool,
    /// Where the song stops in its render: MIDI effects that play on to the
    /// song's end and the loops of a key stop there too.
    pub(super) end: Tick,
    /// Each channel taken, with whether its automation is off.
    pub(super) own: Vec<(StripId, bool, Vec<PluginSlot>)>,
    /// Also the channels that bring them only a loop, without the rest.
    pub(super) keys: Vec<Strip>,
    pub(super) vcas: Vec<KeyVca>,
    pub(super) instruments: Vec<(Whose, Destination)>,
    pub(super) effects: Vec<(Whose, LaneId, Vec<InputFx>)>,
    pub(super) events: Vec<(Whose, ResolvedEvent)>,
    pub(super) files: Vec<File>,
    /// What was not there. A file made without it is not what the song
    /// plays once it is back.
    pub(super) missing: Missing,
}

/// What a VCA does to the keys in it.
#[derive(PartialEq)]
pub(super) struct KeyVca {
    id: VcaId,
    pub(super) keys: Vec<StripId>,
    gain_db: f64,
    mute: bool,
    automation_off: bool,
}

/// The audio of a media item: by its hash, else by its path.
#[derive(PartialEq)]
pub(super) struct File {
    pub(super) whose: Whose,
    pub(super) media: MediaId,
    audio: String,
    rate: u32,
    frames: u64,
}

impl File {
    /// Whether it holds what `other` holds, whoever plays it.
    pub(super) fn same_audio(&self, other: &File) -> bool {
        (&self.audio, self.rate, self.frames) == (&other.audio, other.rate, other.frames)
    }
}

/// What a render of `parts` at `rate` depends on in `doc`, with tails of at
/// most `tail_cap` frames and without what is `gone`.
pub(crate) fn depends(
    doc: &Document,
    seq: SeqId,
    parts: &[Part],
    rate: u32,
    tail_cap: u64,
    gone: &Gone<'_>,
) -> Depends {
    let song = doc.sequence(seq).ok();
    let song = song.map(|s| (s.tempo.clone(), s.meter.clone(), s.start_offset));
    let heard = hear(doc, seq, parts, tail_cap).unwrap_or_default();
    Depends {
        rate,
        song,
        parts: heard.iter().map(|h| h.sound(seq, gone)).collect(),
    }
}

/// The `parts` whose sound one of `targets` changes: what is
/// being written as automation comes in the song only later.
pub(crate) fn ridden(
    doc: &Document,
    seq: SeqId,
    parts: &[Part],
    tail_cap: u64,
    targets: &[AutomationTarget],
) -> Stale {
    let mut stale = Stale::default();
    if targets.is_empty() {
        return stale;
    }
    let heard = hear(doc, seq, parts, tail_cap).unwrap_or_default();
    for (i, h) in heard.iter().enumerate() {
        let sides = h.sides();
        for t in targets.iter().filter(|t| h.hears_target(**t)) {
            stale.add(i, [h.whose_target(&sides, *t)]);
        }
    }
    stale
}

/// The channels a part's own sound and its keys come through.
struct Sides {
    own: BTreeSet<StripId>,
    keys: BTreeSet<StripId>,
}

impl Sides {
    /// Whose `strip` is. What a source plays into its own key is its own.
    fn of(&self, strip: StripId, by_source: impl FnOnce() -> bool) -> Whose {
        let own = self.own.contains(&strip) && (!self.keys.contains(&strip) || by_source());
        if own {
            Whose::Source
        } else {
            Whose::Key(strip)
        }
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
    fn sides(&self) -> Sides {
        let (own, keys) = self.fed();
        Sides {
            own: &own | &self.own,
            keys: &keys | &self.keys,
        }
    }

    /// Whose sound `target`, which it hears, changes.
    fn whose_target(&self, sides: &Sides, target: AutomationTarget) -> Whose {
        use AutomationTarget as T;
        let doc = self.doc();
        let fed_by = |dest| strip_for(doc, Some(dest), None);
        let strip = match target {
            T::StripFader(s) | T::StripPan(s) | T::StripMute(s) | T::SendLevel(s, _) => Some(s),
            // One of another channel silences the keys.
            T::StripSolo(s) if sides.own.contains(&s) || sides.keys.contains(&s) => Some(s),
            T::StripSolo(_) => None,
            T::VcaFader(v) => {
                let v = doc.mixer().vca(v).ok();
                v.and_then(|v| v.members.iter().find(|s| self.keys.contains(s)).copied())
            }
            T::VelocityScale(dest) => fed_by(dest),
            T::PluginParam(slot, _) => match doc.find_slot(slot) {
                Some(SlotOwner::Insert(s, _) | SlotOwner::Eq(s)) => Some(s),
                Some(SlotOwner::Instrument(dest)) => fed_by(dest),
                None => None,
            },
        };
        match strip.or_else(|| self.keys.first().copied()) {
            Some(s) => sides.of(s, || true),
            None => Whose::Source,
        }
    }

    fn sound(&self, seq: SeqId, gone: &Gone<'_>) -> PartSound {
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
        let loopers = self.loopers.iter().filter_map(|s| m.strip(*s).ok());
        let loopers = loopers.map(|s| self.looper_strip(s));
        let keys: Vec<Strip> = self
            .keys
            .iter()
            .filter_map(|s| m.strip(*s).ok())
            .map(|s| self.key_strip(s))
            .chain(loopers)
            .collect();
        let sides = self.sides();
        let whose = |ev: &ResolvedEvent| match ev.body {
            EventBody::Automation { target, .. } => self.whose_target(&sides, target),
            _ => strip_of_event(doc, ev).map_or(Whose::Source, |s| {
                sides.of(s, || in_part(doc, &self.part, ev))
            }),
        };
        let events = self.events().into_iter();
        let events: Vec<_> = events.map(|ev| (whose(ev), unnamed(ev))).collect();
        let moved = |vca: VcaId| {
            events.iter().any(|(_, ev)| {
                matches!(ev.body, EventBody::Automation { target, .. }
                    if target == AutomationTarget::VcaFader(vca))
            })
        };
        let vcas = m.vcas().values().filter_map(|v| {
            let mut members: Vec<StripId> = v.members.iter().copied().collect();
            // Of a channel that brings only a loop it is the mute that counts.
            members.retain(|s| self.keys.contains(s) || (v.mute && self.loopers.contains(s)));
            members.sort_unstable();
            // At 0 dB it changes nothing.
            let acts = v.gain_db != 0.0 || v.mute || moved(v.id);
            (acts && !members.is_empty()).then(|| KeyVca {
                id: v.id,
                keys: members,
                gain_db: v.gain_db,
                mute: v.mute,
                automation_off: off(v.automation),
            })
        });
        let vcas: Vec<KeyVca> = vcas.collect();
        let instruments = self.instruments().map(|d| {
            let strip = strip_for(doc, Some(d.id), None);
            let whose = strip.map_or(Whose::Source, |s| sides.of(s, || true));
            let kind = match &d.kind {
                DestKind::PluginInstrument { slot } => {
                    DestKind::PluginInstrument { slot: plain(slot) }
                }
                other => other.clone(),
            };
            let name = String::new();
            (
                whose,
                Destination {
                    name,
                    kind,
                    ..d.clone()
                },
            )
        });
        PartSound {
            part: self.part.clone(),
            loose: self.loose,
            end: self.end,
            own: own.collect(),
            vcas,
            instruments: instruments.collect(),
            effects: self.effects(seq, &sides),
            missing: self.missing(seq, gone),
            files: files(doc, &events, &keys),
            keys,
            events,
        }
    }

    /// Key channel `s` without what is not heard.
    fn key_strip(&self, s: &Strip) -> Strip {
        let mut key = s.clone();
        key.name.clear();
        key.colour = None;
        key.co_producer = false;
        // The loops that go elsewhere are not heard.
        let plain = |p: &PluginSlot| {
            let heard = loop_reaches(s.id, p, &self.keys);
            PluginSlot {
                looper: p.looper.clone().filter(|_| heard),
                ..plain(p)
            }
        };
        key.eq = s.eq.as_ref().map(plain);
        key.inserts = s.inserts.iter().map(plain).collect();
        let sends = s.sends.iter().filter(|x| self.hears_send(x));
        key.sends = sends
            .map(|x| AuxSend {
                co_producer: false,
                ..*x
            })
            .collect();
        if key.automation != AutomationMode::Off {
            key.automation = AutomationMode::Read;
        }
        key
    }

    /// Channel `s` with only its loops that go to a key, and what silences
    /// them.
    fn looper_strip(&self, s: &Strip) -> Strip {
        let mut with = self.key_strip(s);
        (with.gain_db, with.pan, with.output) = (0.0, 0.0, Output::Master);
        with.sends = Default::default();
        with.eq = with.eq.filter(|p| p.looper.is_some());
        with.inserts.retain(|p| p.looper.is_some());
        with
    }

    /// The tracks' MIDI effects that play into it.
    fn effects(&self, seq: SeqId, sides: &Sides) -> Vec<(Whose, LaneId, Vec<InputFx>)> {
        let doc = self.doc();
        let (own, keys) = self.fed();
        let hears = |lane: LaneId, dest| {
            strip_for(doc, dest, None)
                .is_some_and(|s| keys.contains(&s) || (own.contains(&s) && lane == self.part.lane))
        };
        let lanes = doc.sequence(seq).into_iter().flat_map(|s| &s.lanes);
        let lanes = lanes.filter(|l| !l.mute && !l.acts_on.is_input() && hears(l.id, l.midi_dest));
        let on = |l: &core_model::lane::Lane| {
            let fx: Vec<_> = l.input_fx.iter().filter(|f| !f.bypass).cloned().collect();
            let whose = strip_for(doc, l.midi_dest, None)
                .map_or(Whose::Source, |s| sides.of(s, || l.id == self.part.lane));
            (!fx.is_empty()).then_some((whose, l.id, fx))
        };
        lanes.filter_map(on).collect()
    }
}

/// `ev` without its region's name.
fn unnamed(ev: &ResolvedEvent) -> ResolvedEvent {
    let mut ev = ev.clone();
    if let EventBody::AudioRegion { name, .. } = &mut ev.body {
        *name = None;
    }
    ev
}

/// The files that `events` and the loops on `keys` play.
fn files(doc: &Document, events: &[(Whose, ResolvedEvent)], keys: &[Strip]) -> Vec<File> {
    let regions = events.iter().filter_map(|(whose, ev)| match ev.body {
        EventBody::AudioRegion { media, .. } => Some((*whose, media)),
        _ => None,
    });
    let loops = keys.iter().flat_map(|s| {
        let sets = s.chain().filter_map(|p| p.looper.as_deref());
        let layers = sets.flat_map(|x| x.loops.iter().flat_map(|l| &l.layers));
        layers.map(|l| (Whose::Key(s.id), l.media))
    });
    let used: BTreeSet<(Whose, MediaId)> = regions.chain(loops).collect();
    let items = used
        .iter()
        .filter_map(|(whose, m)| Some((whose, doc.media().get(m)?)));
    items
        .map(|(whose, m)| File {
            whose: *whose,
            media: m.id,
            audio: m.content_hash.clone().unwrap_or_else(|| m.path.clone()),
            rate: m.sample_rate,
            frames: m.length_frames,
        })
        .collect()
}
