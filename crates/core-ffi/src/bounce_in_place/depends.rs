//! What a render's sound depends on: compared before its file goes in the
//! song, which can be edited while it renders.

use super::{Gone, Heard, Missing, hear};
use core_model::automation::{AutomationMode, AutomationTarget};
use core_model::document::{DestKind, Destination, Document};
use core_model::event::EventBody;
use core_model::ids::{LaneId, MediaId, SeqId, StripId, VcaId};
use core_model::input_fx::InputFx;
use core_model::meter::MeterMap;
use core_model::mixer::{AuxSend, PluginSlot, Strip};
use core_model::query::ResolvedEvent;
use core_model::query::bounced::Part;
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

/// What one part's sound depends on.
#[derive(PartialEq)]
pub(super) struct PartSound {
    /// With the regions that overlap it now.
    part: Part,
    loose: bool,
    /// Where the song stops in its render: MIDI effects that play on to the
    /// song's end and the loops of a key stop there too.
    end: Tick,
    /// Each channel taken, with whether its automation is off.
    pub(super) own: Vec<(StripId, bool, Vec<PluginSlot>)>,
    pub(super) keys: Vec<Strip>,
    vcas: Vec<KeyVca>,
    pub(super) instruments: Vec<Destination>,
    effects: Vec<(LaneId, Vec<InputFx>)>,
    events: Vec<ResolvedEvent>,
    files: Vec<File>,
    /// What was not there. A file made without it is not what the song
    /// plays once it is back.
    pub(super) missing: Missing,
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

/// The `parts`, by their index, whose sound one of `targets` changes: what is
/// being written as automation comes in the song only later.
pub(crate) fn ridden(
    doc: &Document,
    seq: SeqId,
    parts: &[Part],
    tail_cap: u64,
    targets: &[AutomationTarget],
) -> BTreeSet<usize> {
    if targets.is_empty() {
        return BTreeSet::new();
    }
    let heard = hear(doc, seq, parts, tail_cap).unwrap_or_default();
    let hears = |h: &Heard| targets.iter().any(|t| h.hears_target(*t));
    let heard = heard.iter().enumerate();
    heard.filter(|(_, h)| hears(h)).map(|(i, _)| i).collect()
}

/// `p` without what is not heard.
fn plain(p: &PluginSlot) -> PluginSlot {
    PluginSlot {
        co_producer: false,
        ..p.clone()
    }
}

impl Heard {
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
        let keys: Vec<Strip> = self
            .keys
            .iter()
            .filter_map(|s| m.strip(*s).ok())
            .map(|s| self.key_strip(s))
            .collect();
        let events: Vec<ResolvedEvent> = self.events().into_iter().map(unnamed).collect();
        let moved = |vca: VcaId| {
            events.iter().any(|ev| {
                matches!(ev.body, EventBody::Automation { target, .. }
                    if target == AutomationTarget::VcaFader(vca))
            })
        };
        let vcas = m.vcas().values().filter_map(|v| {
            let mut members: Vec<StripId> = v.members.iter().copied().collect();
            members.retain(|s| self.keys.contains(s));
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
        PartSound {
            part: self.part.clone(),
            loose: self.loose,
            end: self.end,
            own: own.collect(),
            vcas,
            instruments: instruments.collect(),
            effects: self.effects(seq),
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

    /// The tracks' MIDI effects that play into it.
    fn effects(&self, seq: SeqId) -> Vec<(LaneId, Vec<InputFx>)> {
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
            (!fx.is_empty()).then_some((l.id, fx))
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
