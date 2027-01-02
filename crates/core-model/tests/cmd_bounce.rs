//! Bounce in Place: finished files become tracks below their sources, each
//! with a copy of the channel it was taken from, in one undo step.

use core_model::automation::{AutomationMode, AutomationTarget, SendIndex, fader_norm, strip_of};
use core_model::command::bounce::bounced_names;
use core_model::command::{
    AudioCmd, BounceCmd, BouncedTrack, Command, DrumCmd, EventCmd, GroupCmd, LaneCmd, LooperCmd,
    MixerCmd, NewLoop, NewMedia, RegionCmd, Report, RoutingCmd, SequenceCmd,
};
use core_model::document::{DestKind, Document, MediaOrigin};
use core_model::error::ModelError;
use core_model::event::{Event, EventBody, EventSpec, Fade, LoopCount};
use core_model::groups::MAX_MEMBERS;
use core_model::history::History;
use core_model::ids::{AnyId, DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use core_model::input_fx::{Euclid, EuclidSource, InputFx, InputFxKind};
use core_model::lane::FxActsOn;
use core_model::looper::LoopUnit;
use core_model::marks::lane_strip;
use core_model::mixer::{AuxSend, Output, ParamId, PluginFormat, PluginRef, StripKind, Swatch};
use core_model::query::bounced::{Part, audible_copy, strip_of_event, taken};
use core_model::query::{ResolvedEvent, flatten, seq_length};
use core_model::rules::validate;
use core_model::selection::ViewFilter;
use core_model::sequence::SeqLength;
use core_model::shape::SegmentShape;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};
use std::collections::{BTreeMap, BTreeSet};

const Q: i64 = PPQ;
const SONG: SeqId = SeqId(0);
/// Frames in a beat at 120 BPM.
const BEAT: u64 = 24_000;

fn plugin(id: &str, name: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Builtin,
        id: id.into(),
        name: name.into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    }
}

fn note(beat: i64, beats: i64) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::note(60, 100, Tick(beats * Q)))
}

fn point(beat: i64, target: AutomationTarget, value: f64) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::automation(target, value))
}

struct Song {
    h: History,
    files: u32,
}

impl Song {
    /// An empty song: no track.
    fn new() -> Song {
        let mut s = Song {
            h: History::new(Document::new()),
            files: 0,
        };
        s.run(Command::Sequence(SequenceCmd::New {
            name: "Song".into(),
        }));
        let lane = s.doc().sequence(SONG).unwrap().lanes[0].id;
        s.run(Command::Lane(LaneCmd::Remove { seq: SONG, lane }));
        s
    }

    fn doc(&self) -> &Document {
        self.h.doc()
    }

    fn try_run(&mut self, c: Command) -> core_model::Result<Report> {
        self.h.execute(&c, &ViewFilter::default())
    }

    #[track_caller]
    fn run(&mut self, c: Command) -> Report {
        let r = self.try_run(c).unwrap();
        assert_eq!(validate(self.doc()), Vec::<String>::new());
        r
    }

    /// A plug-in instrument and its channel.
    fn inst(&mut self, name: &str) -> (DestId, StripId) {
        self.run(Command::Routing(RoutingCmd::AddDestination {
            name: name.into(),
            kind: DestKind::plugin(name),
            default_patch: None,
        }));
        let dest = *self.doc().instruments().keys().next_back().unwrap();
        let strip = self.doc().mixer().find_kind(StripKind::Instrument(dest));
        (dest, strip.unwrap())
    }

    /// A track on `dest`, at the end.
    fn track(&mut self, name: &str, dest: DestId) -> LaneId {
        let r = self.run(Command::Lane(LaneCmd::Add {
            seq: SONG,
            name: name.into(),
            index: None,
        }));
        let lane = r.created.iter().find_map(|id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        let lane = lane.unwrap();
        self.run(Command::Lane(LaneCmd::SetDest {
            seq: SONG,
            lane,
            dest: Some(dest),
        }));
        lane
    }

    /// A track with one note of a beat, on an instrument of its own.
    fn own(&mut self, name: &str) -> (LaneId, StripId) {
        let (dest, strip) = self.inst(name);
        let lane = self.track(name, dest);
        self.insert(lane, vec![note(0, 1)]);
        (lane, strip)
    }

    fn insert(&mut self, lane: LaneId, events: Vec<EventSpec>) {
        let seq = SONG;
        self.run(Command::Event(EventCmd::Insert { seq, lane, events }));
    }

    fn flags(&mut self, lane: LaneId, mute: bool, solo: bool) {
        self.run(Command::Lane(LaneCmd::SetFlags {
            seq: SONG,
            lane,
            mute: Some(mute),
            solo: Some(solo),
            arm: None,
        }));
    }

    fn lock(&mut self, lanes: &[LaneId]) {
        self.run(Command::Lane(LaneCmd::SetLocked {
            seq: SONG,
            lanes: lanes.to_vec(),
            locked: true,
        }));
    }

    fn mixer(&mut self, c: MixerCmd) -> Report {
        self.run(Command::Mixer(c))
    }

    fn bus(&mut self, name: &str) -> StripId {
        let r = self.mixer(MixerCmd::AddBus {
            name: name.into(),
            index: None,
        });
        match r.created[0] {
            AnyId::Strip(id) => id,
            _ => panic!("no strip"),
        }
    }

    fn plug(&mut self, strip: StripId, plugin: PluginRef) -> PluginInstanceId {
        let r = self.mixer(MixerCmd::AddInsert {
            strip,
            index: None,
            plugin,
        });
        match r.created[0] {
            AnyId::Plugin(id) => id,
            _ => panic!("no slot"),
        }
    }

    /// A Compressor on `strip` that listens to `source`.
    fn key(&mut self, strip: StripId, source: StripId) -> PluginInstanceId {
        let slot = self.plug(strip, plugin("compressor", "Compressor"));
        self.mixer(MixerCmd::SetSidechain {
            slot,
            source: Some(source),
        });
        slot
    }

    fn listens_to(&self, slot: PluginInstanceId) -> StripId {
        self.doc().plugin_slot(slot).unwrap().sidechain.unwrap()
    }

    fn media(&mut self, frames: u64) -> NewMedia {
        self.files += 1;
        NewMedia {
            path: format!("Media/bounce {}.caf", self.files),
            sample_rate: 48_000,
            channels: 2,
            length_frames: frames,
            content_hash: format!("hash-{}", self.files),
            name: format!("Bounce {}", self.files),
        }
    }

    /// What a bounce of `lane` from `from` made: `beats` beats from the start.
    fn piece(
        &mut self,
        lane: LaneId,
        regions: Option<&[EventId]>,
        from: StripId,
        beats: u64,
    ) -> BouncedTrack {
        BouncedTrack {
            part: Part {
                lane,
                regions: regions.map(|r| r.iter().copied().collect()),
            },
            from,
            media: self.media(beats * BEAT),
            tick: Tick(0),
            source_offset: 0,
            length: beats * BEAT,
        }
    }

    fn whole(&mut self, lane: LaneId, from: StripId) -> BouncedTrack {
        self.piece(lane, None, from, 1)
    }

    /// Bounces `tracks`, and checks every move in the song.
    #[track_caller]
    fn bounce(&mut self, tracks: Vec<BouncedTrack>) -> Bounced {
        let before = self.doc().clone();
        let r = self.run(in_place(tracks.clone()));
        let lanes = r.created.iter().filter_map(|id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        let lanes: Vec<LaneId> = lanes.collect();
        let b = Bounced {
            strips: lanes
                .iter()
                .map(|l| lane_strip(self.doc(), *l).unwrap())
                .collect(),
            lanes,
            warnings: r.warnings,
        };
        check_moves(&before, self.doc(), &tracks, &b);
        b
    }

    /// A sequence named `name`, with one track and nothing on it.
    fn sequence(&mut self, name: &str) -> (SeqId, LaneId) {
        self.run(Command::Sequence(SequenceCmd::New { name: name.into() }));
        let seq = *self.doc().sequences().keys().next_back().unwrap();
        (seq, self.doc().sequence(seq).unwrap().lanes[0].id)
    }

    fn insert_in(&mut self, seq: SeqId, lane: LaneId, events: Vec<EventSpec>) {
        self.run(Command::Event(EventCmd::Insert { seq, lane, events }));
    }

    /// The references on `lane`.
    fn uses(&self, lane: LaneId) -> Vec<EventId> {
        let events = self.events(lane);
        let uses = events
            .iter()
            .filter(|e| matches!(e.body, EventBody::Reference { .. }));
        uses.map(|e| e.id).collect()
    }

    /// The instrument of channel `strip`.
    fn dest(&self, strip: StripId) -> DestId {
        match self.doc().mixer().strip(strip).unwrap().kind {
            StripKind::Instrument(dest) => dest,
            _ => panic!("no instrument"),
        }
    }

    fn names(&self) -> Vec<&str> {
        let lanes = &self.doc().sequence(SONG).unwrap().lanes;
        lanes.iter().map(|l| l.name.as_str()).collect()
    }

    fn events(&self, lane: LaneId) -> Vec<Event> {
        let take = self.doc().lane(SONG, lane).unwrap().active().unwrap();
        take.events.values().cloned().collect()
    }

    /// The automation on `lane`: tick, target, value and shape, in order.
    fn points(&self, lane: LaneId) -> Vec<(i64, AutomationTarget, f64, SegmentShape)> {
        let events = self.events(lane);
        let point = |e: &Event| match e.body {
            EventBody::Automation {
                target,
                value,
                shape,
            } => Some((e.tick.0, target, value, shape)),
            _ => None,
        };
        events.iter().filter_map(point).collect()
    }

    /// The MIDI regions on `lane`.
    fn regions(&self, lane: LaneId) -> Vec<EventId> {
        let events = self.events(lane);
        let regions = events
            .iter()
            .filter(|e| matches!(e.body, EventBody::MidiRegion { .. }));
        regions.map(|e| e.id).collect()
    }

    /// The length in frames of the one audio region on `lane`.
    fn frames(&self, lane: LaneId) -> u64 {
        let lengths: Vec<u64> = self
            .events(lane)
            .iter()
            .filter_map(|e| match e.body {
                EventBody::AudioRegion { length, .. } => Some(length),
                _ => None,
            })
            .collect();
        assert_eq!(lengths.len(), 1);
        lengths[0]
    }
}

struct Bounced {
    lanes: Vec<LaneId>,
    strips: Vec<StripId>,
    warnings: Vec<String>,
}

fn in_place(tracks: Vec<BouncedTrack>) -> Command {
    Command::Bounce(BounceCmd::InPlace { seq: SONG, tracks })
}

const NONE: Vec<String> = Vec::new();

/// A use of `seq`, `transpose` semitones up, for `length`.
fn used(seq: SeqId, tick: Tick, transpose: i8, length: Option<Tick>) -> EventSpec {
    let body = EventBody::Reference {
        seq,
        length,
        loop_count: LoopCount::Count(1),
        transpose,
    };
    EventSpec::new(tick, body)
}

/// The values of each control as they play: tick, value and shape, in order.
type Moves = BTreeMap<AutomationTarget, Vec<(i64, f64, SegmentShape)>>;

fn plays(doc: &Document) -> Vec<ResolvedEvent> {
    let all = flatten(doc, SONG, None, &ViewFilter::default());
    all.unwrap().collect()
}

fn moves(flat: &[ResolvedEvent]) -> Moves {
    let mut out = Moves::new();
    for ev in flat {
        if let EventBody::Automation {
            target,
            value,
            shape,
        } = ev.body
        {
            let at = out.entry(target).or_default();
            at.push((ev.tick.0, value, shape));
        }
    }
    out
}

fn strips_heard(doc: &Document, flat: &[ResolvedEvent]) -> BTreeSet<StripId> {
    let sounds = |ev: &&ResolvedEvent| {
        matches!(
            ev.body,
            EventBody::Note { .. } | EventBody::AudioRegion { .. }
        )
    };
    let heard = flat.iter().filter(sounds);
    heard.filter_map(|ev| strip_of_event(doc, ev)).collect()
}

/// Compares the controls that count in two forms of the song. Only the
/// order of the moves on one tick may differ; tells whether that changes
/// the value the control goes to or the one it goes on from.
#[track_caller]
fn swapped(before: &Document, after: &Document, tracks: &[BouncedTrack], b: &Bounced) -> bool {
    use AutomationTarget as T;
    let flat = plays(after);
    let (was, now) = (moves(&plays(before)), moves(&flat));
    let heard = strips_heard(after, &flat);
    let targets: BTreeSet<T> = was.keys().chain(now.keys()).copied().collect();
    let mut swapped = false;
    for t in targets {
        let strip = match t {
            T::VelocityScale(d) => after.mixer().find_kind(StripKind::Instrument(d)),
            _ => strip_of(after, t),
        };
        if strip.is_some_and(|s| b.strips.contains(&s)) {
            continue;
        }
        // An old channel that nothing plays through any more only counts
        // for its solo: that one silences the others.
        let left = |s| tracks.iter().any(|t| t.from == s) && !heard.contains(&s);
        if strip.is_some_and(left) && !matches!(t, T::StripSolo(_)) {
            continue;
        }
        let (was, now) = (by_tick(was.get(&t)), by_tick(now.get(&t)));
        assert!(was.keys().eq(now.keys()), "{t:?}: {was:?} became {now:?}");
        for (was, now) in was.values().zip(now.values()) {
            let sorted = |x: &[(f64, SegmentShape)]| {
                let mut x: Vec<String> = x.iter().map(|p| format!("{p:?}")).collect();
                x.sort();
                x
            };
            assert_eq!(sorted(was), sorted(now), "{t:?}");
            swapped |= was.last() != now.last() || (!t.is_stepped() && was[0].0 != now[0].0);
        }
    }
    swapped
}

fn by_tick(
    moves: Option<&Vec<(i64, f64, SegmentShape)>>,
) -> BTreeMap<i64, Vec<(f64, SegmentShape)>> {
    let mut out: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (tick, value, shape) in moves.into_iter().flatten() {
        out.entry(*tick).or_default().push((*value, *shape));
    }
    out
}

/// `doc` without solos, and with `lanes` not muted.
fn heard_with(doc: &Document, lanes: impl IntoIterator<Item = LaneId>) -> Document {
    let whole = |lane| Part {
        lane,
        regions: None,
    };
    let parts: Vec<Part> = lanes.into_iter().map(whole).collect();
    audible_copy(doc, SONG, &parts)
}

fn is_heard(doc: &Document, lane: LaneId) -> bool {
    let lanes = &doc.sequence(SONG).unwrap().lanes;
    let any_solo = lanes.iter().any(|l| l.solo);
    let l = doc.lane(SONG, lane).unwrap();
    !l.mute && (l.solo || !any_solo)
}

/// Every control in the song moves as before the bounce, and those of an
/// old channel move the new one that plays instead: as the song is, and
/// with no track muted or soloed. What differs has a sentence.
#[track_caller]
fn check_moves(before: &Document, after: &Document, tracks: &[BouncedTrack], b: &Bounced) {
    use AutomationTarget as T;
    let was = moves(&plays(before));
    let now = moves(&plays(after));
    // The moves of all tracks that are not muted.
    let unsoloed = moves(&plays(&heard_with(before, [])));

    let mut swap = swapped(before, after, tracks, b);
    let all = |d: &Document| -> Vec<LaneId> {
        let lanes = &d.sequence(SONG).unwrap().lanes;
        lanes.iter().map(|l| l.id).collect()
    };
    let gone = |l: &LaneId| {
        let mut parts = tracks.iter().map(|t| &t.part);
        parts.any(|p| p.lane == *l && p.regions.is_none())
    };
    let mut left = all(after);
    left.retain(|l| !gone(l));
    let (old, new) = (heard_with(before, all(before)), heard_with(after, left));
    swapped(&old, &new, tracks, b);
    // A silent source counts as it will be heard.
    for t in tracks {
        let lane = t.part.lane;
        if t.part.regions.is_some() && !is_heard(before, lane) {
            let made = tracks.iter().zip(&b.lanes);
            let ours = made.filter(|(t, _)| t.part.lane == lane).map(|(_, l)| *l);
            let new = heard_with(after, ours.chain([lane]));
            let old = heard_with(before, [lane]);
            swap |= swapped(&old, &new, tracks, b);
        }
    }
    let said = b.warnings.iter().any(|w| w.contains(" has two moves of "));
    assert_eq!(said, swap, "{:?}", b.warnings);

    let lanes = &after.sequence(SONG).unwrap().lanes;
    let any_solo = lanes.iter().any(|l| l.solo);
    for ((t, lane), new) in tracks.iter().zip(&b.lanes).zip(&b.strips) {
        let lane = after.lane(SONG, *lane).unwrap();
        let of = |s| {
            let own = [T::StripFader, T::StripPan, T::StripMute, T::StripSolo].map(|f| f(s));
            own.into_iter()
                .chain((0..4).map(move |i| T::SendLevel(s, SendIndex(i))))
        };
        let silent = lane.mute || (any_solo && !lane.solo);
        let mut differs = false;
        // What it plays once it is heard.
        let old_moves = moves(&plays(&heard_with(before, [t.part.lane])));
        let new_moves = moves(&plays(&heard_with(after, [lane.id])));
        for (old, new) in of(t.from).zip(of(*new)) {
            assert_eq!(new_moves.get(&new), old_moves.get(&old), "{new:?}");
            let (was, now) = (was.get(&old), now.get(&new));
            if silent {
                assert_eq!(now, None);
                continue;
            }
            differs |= was != now;
            // What is new is what the solo silenced, and nothing else.
            assert_eq!(now, unsoloed.get(&old), "{new:?}, was {was:?}");
        }
        let said = format!("{} follows moves on ", lane.name);
        let said = b.warnings.iter().any(|w| w.starts_with(&said));
        assert_eq!(said, differs, "{}", lane.name);
        // Nothing turns the solo of a silent track's channel off.
        if silent && after.mixer().strip(*new).unwrap().solo {
            assert_eq!(was.get(&T::StripSolo(t.from)), None);
        }
    }
}

#[test]
fn a_whole_track_becomes_a_track_below_it() {
    let mut s = Song::new();
    s.own("Keys");
    let (pad, strip) = s.own("Pad");
    s.own("Bass");
    s.mixer(MixerCmd::SetColour {
        strip,
        colour: Some(Swatch::Teal),
    });
    let events = s.events(pad);
    let before = s.doc().clone();
    let depth = s.h.undo_depth();
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.names(), ["Keys", "Pad", "Pad (bounced)", "Bass"]);
    assert_eq!(b.warnings, NONE);
    let d = s.doc();
    let new = d.lane(SONG, b.lanes[0]).unwrap();
    assert!(!new.mute && !new.solo && !new.arm && new.input.is_none());
    let channel = d.mixer().strip(b.strips[0]).unwrap();
    assert_eq!(channel.name, "Pad (bounced)");
    assert_eq!(channel.colour, Some(Swatch::Teal));
    assert_eq!(s.frames(b.lanes[0]), BEAT);
    assert!(d.lane(SONG, pad).unwrap().mute);
    assert!(!d.mixer().strip(strip).unwrap().mute, "never the channel");
    assert_eq!(s.events(pad), events);
    let media = d.media().values().next_back().unwrap();
    assert_eq!(media.origin, MediaOrigin::Bounced);
    assert_eq!(s.h.undo_depth(), depth + 1);
    assert_eq!(s.h.undo_label(), Some("Bounce in Place"));
    s.h.undo().unwrap();
    assert_eq!(*s.doc(), before);
}

#[test]
fn redo_brings_back_the_same_media_id() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let t = s.whole(pad, strip);
    s.bounce(vec![t]);
    let after = s.doc().clone();
    let id = *after.media().keys().next_back().unwrap();
    s.h.undo().unwrap();
    assert!(!s.doc().media().contains_key(&id));
    s.h.redo().unwrap();
    assert!(s.doc().media().contains_key(&id));
    assert_eq!(*s.doc(), after);
}

#[test]
fn the_channel_is_copied() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let (verb, sum) = (s.bus("Reverb"), s.bus("Sum"));
    s.plug(strip, plugin("limiter", "Limiter"));
    let eq = plugin("eq", "EQ");
    s.mixer(MixerCmd::SetEq {
        strip,
        plugin: Some(eq.clone()),
    });
    s.mixer(MixerCmd::SetGain {
        strip,
        gain_db: -6.5,
    });
    s.mixer(MixerCmd::SetPan { strip, pan: -0.3 });
    s.mixer(MixerCmd::SetMute { strip, mute: true });
    s.mixer(MixerCmd::SetSolo { strip, solo: true });
    s.mixer(MixerCmd::AddSend {
        strip,
        send: AuxSend {
            level_db: -12.0,
            pre_fader: true,
            enabled: false,
            ..AuxSend::new(verb)
        },
    });
    s.mixer(MixerCmd::SetOutput {
        strip,
        output: Output::Bus(sum),
    });
    let colour = Swatch::Red;
    s.run(Command::Groups(GroupCmd::NewGroup {
        name: "Group 1".into(),
        colour,
        members: vec![strip],
    }));
    for (name, members) in [("VCA 1", vec![]), ("VCA 2", vec![strip])] {
        s.run(Command::Groups(GroupCmd::NewVca {
            name: name.into(),
            colour,
            members,
        }));
    }
    // New channels get an EQ, but this one's sound went through one.
    s.h.set_new_strip_eq(Some(eq));
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(b.warnings, NONE);
    let m = s.doc().mixer();
    let (old, new) = (m.strip(strip).unwrap(), m.strip(b.strips[0]).unwrap());
    assert_eq!((new.gain_db, new.pan), (-6.5, -0.3));
    assert!(new.mute && new.solo);
    assert_eq!(new.sends, old.sends);
    assert_eq!(new.output, Output::Bus(sum));
    assert!(new.eq.is_none() && new.inserts.is_empty());
    let both = [strip, b.strips[0]];
    let group = m.groups().values().next().unwrap();
    assert!(group.members.iter().eq(&both));
    let vcas: Vec<Vec<StripId>> = m
        .vcas()
        .values()
        .map(|v| v.members.iter().copied().collect())
        .collect();
    assert_eq!(vcas, [vec![], both.to_vec()]);
}

#[test]
fn a_full_group_is_left_out() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let mut members = vec![strip];
    for i in 1..MAX_MEMBERS {
        members.push(s.bus(&format!("Bus {i}")));
    }
    let colour = Swatch::Red;
    s.run(Command::Groups(GroupCmd::NewGroup {
        name: "Band".into(),
        colour,
        members: members.clone(),
    }));
    s.run(Command::Groups(GroupCmd::NewVca {
        name: "All".into(),
        colour,
        members,
    }));
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(
        b.warnings,
        [
            "Band is full, so Pad (bounced) is not in it.",
            "VCA All is full, so Pad (bounced) is not in it.",
        ]
    );
}

#[test]
fn write_mode_becomes_read() {
    for mode in AutomationMode::ALL {
        let mut s = Song::new();
        let (pad, strip) = s.own("Pad");
        s.mixer(MixerCmd::SetAutomationMode {
            strips: vec![strip],
            mode,
        });
        let t = s.whole(pad, strip);
        let b = s.bounce(vec![t]);
        let new = s.doc().mixer().strip(b.strips[0]).unwrap().automation;
        let want = match mode {
            AutomationMode::Off => AutomationMode::Off,
            _ => AutomationMode::Read,
        };
        assert_eq!(new, want, "{mode:?}");
    }
}

#[test]
fn fader_moves_follow() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let (moves, _) = s.own("Moves");
    let bus = s.bus("Reverb");
    s.mixer(MixerCmd::AddSend {
        strip,
        send: AuxSend::new(bus),
    });
    let fader = AutomationTarget::StripFader(strip);
    let curve = SegmentShape::EaseIn { bend: 300 };
    let mut curved = point(2, fader, 0.25);
    curved.body = EventBody::automation_shaped(fader, 0.25, curve);
    // The second at beat 2 has the lower value: the order is kept.
    let send = |s| AutomationTarget::SendLevel(s, SendIndex(0));
    s.insert(
        moves,
        vec![
            point(1, fader, fader_norm(-3.0)),
            point(2, fader, 0.75),
            curved,
            point(3, send(strip), 0.5),
            point(3, AutomationTarget::StripFader(bus), 0.5),
        ],
    );
    let held = s.points(moves);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    let fader = AutomationTarget::StripFader(b.strips[0]);
    let line = SegmentShape::Straight;
    assert_eq!(
        s.points(b.lanes[0]),
        [
            (Q, fader, fader_norm(-3.0), line),
            (2 * Q, fader, 0.75, line),
            (2 * Q, fader, 0.25, curve),
            (3 * Q, send(b.strips[0]), 0.5, line),
        ]
    );
    assert_eq!(s.points(moves), held);
}

#[test]
fn every_control_of_the_channel_follows_when_it_plays() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let (silent, _) = s.own("Silent");
    use AutomationTarget as T;
    let of = |c| [T::StripPan(c), T::StripMute(c), T::StripSolo(c)];
    s.insert(pad, of(strip).map(|t| point(1, t, 0.5)).into());
    s.insert(silent, vec![point(1, T::StripFader(strip), 0.5)]);
    s.flags(silent, true, false);
    // A muted source has its moves still, for when it is heard.
    s.flags(pad, true, false);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    let got: Vec<_> = s.points(b.lanes[0]).iter().map(|p| p.1).collect();
    let mut want = of(b.strips[0]).to_vec();
    // The old channel's solo counts though nothing plays there.
    want.push(T::StripSolo(strip));
    assert_eq!(got, want);
}

/// A pad track with moves for its own fader, the master, a VCA and a plug-in
/// on another channel. Those not for its own channel come last.
fn with_foreign_moves() -> (Song, LaneId, StripId, Vec<AutomationTarget>) {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let bus = s.bus("Reverb");
    let slot = s.plug(bus, plugin("delay", "Delay"));
    s.run(Command::Groups(GroupCmd::NewVca {
        name: "All".into(),
        colour: Swatch::Red,
        members: vec![],
    }));
    let m = s.doc().mixer();
    let foreign = vec![
        AutomationTarget::StripFader(m.master()),
        AutomationTarget::VcaFader(*m.vcas().keys().next().unwrap()),
        AutomationTarget::PluginParam(slot, ParamId(1)),
    ];
    let mut points = vec![point(1, AutomationTarget::StripFader(strip), 0.5)];
    points.extend(foreign.iter().map(|t| point(2, *t, 0.5)));
    s.insert(pad, points);
    (s, pad, strip, foreign)
}

#[test]
fn points_for_the_master_are_copied() {
    let (mut s, pad, strip, foreign) = with_foreign_moves();
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    let mut want = vec![AutomationTarget::StripFader(b.strips[0])];
    want.extend(foreign);
    let got: Vec<_> = s.points(b.lanes[0]).iter().map(|p| p.1).collect();
    assert_eq!(got, want);
}

#[test]
fn region_bounces_copy_no_foreign_points() {
    let (mut s, pad, strip, _) = with_foreign_moves();
    let regions = s.regions(pad);
    let t = s.piece(pad, Some(&regions), strip, 1);
    let b = s.bounce(vec![t]);
    let got: Vec<_> = s.points(b.lanes[0]).iter().map(|p| p.1).collect();
    assert_eq!(got, [AutomationTarget::StripFader(b.strips[0])]);
    // Only the regions are muted.
    assert!(!s.doc().lane(SONG, pad).unwrap().mute);
    let muted: Vec<EventId> = s
        .events(pad)
        .iter()
        .filter(|e| e.mute)
        .map(|e| e.id)
        .collect();
    assert_eq!(muted, regions);
}

#[test]
fn a_plug_in_move_on_the_source_channel_is_not_copied() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let slot = s.plug(strip, plugin("delay", "Delay"));
    let StripKind::Instrument(dest) = s.doc().mixer().strip(strip).unwrap().kind else {
        panic!("no instrument");
    };
    let moves = [
        AutomationTarget::PluginParam(slot, ParamId(1)),
        AutomationTarget::VelocityScale(dest),
    ];
    s.insert(pad, moves.map(|t| point(1, t, 0.5)).into());
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.points(b.lanes[0]), []);
    s.h.undo().unwrap();

    // Another track needs them still, on the shared channel.
    let lead = s.track("Lead", dest);
    s.insert(lead, vec![note(2, 1)]);
    let fader = AutomationTarget::StripFader(strip);
    s.insert(pad, vec![point(2, fader, 0.5)]);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    let got: Vec<_> = s.points(b.lanes[0]).iter().map(|p| p.1).collect();
    let own = AutomationTarget::StripFader(b.strips[0]);
    assert_eq!(got, [moves[0], moves[1], own, fader]);
}

#[test]
fn solo_and_mute_move_over() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let state = |s: &Song, lane| {
        let l = s.doc().lane(SONG, lane).unwrap();
        (l.mute, l.solo)
    };
    s.flags(pad, false, true);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(state(&s, b.lanes[0]), (false, true));
    assert_eq!(state(&s, pad), (true, false));
    s.h.undo().unwrap();

    // The other regions go on, so the track stays soloed.
    let regions = s.regions(pad);
    let t = s.piece(pad, Some(&regions), strip, 1);
    let b = s.bounce(vec![t]);
    assert_eq!(state(&s, b.lanes[0]), (false, true));
    assert_eq!(state(&s, pad), (false, true));
    s.h.undo().unwrap();

    s.flags(pad, true, false);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(state(&s, b.lanes[0]), (true, false));
    assert_eq!(state(&s, pad), (true, false));
}

/// Kick, and Bass with a Compressor that listens to it.
fn ducked() -> (Song, LaneId, StripId, PluginInstanceId) {
    let mut s = Song::new();
    let (kick, strip) = s.own("Kick");
    let (_, bass) = s.own("Bass");
    let slot = s.key(bass, strip);
    (s, kick, strip, slot)
}

/// A track named `name` on Kick's instrument, with a note.
fn sharing(s: &mut Song, name: &str) -> LaneId {
    let kick = s.doc().sequence(SONG).unwrap().lanes[0].midi_dest;
    let lane = s.track(name, kick.unwrap());
    s.insert(lane, vec![note(2, 1)]);
    lane
}

const CHECK: &str = "Bass: Compressor still listens to Kick. Check its sidechain.";

#[test]
fn a_sidechain_from_the_whole_track_is_switched() {
    let (mut s, kick, strip, slot) = ducked();
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), b.strips[0]);
    assert_eq!(b.warnings, NONE);
    s.h.undo().unwrap();
    assert_eq!(s.listens_to(slot), strip);
}

#[test]
fn a_muted_track_on_the_channel_is_named() {
    let (mut s, kick, strip, slot) = ducked();
    let snare = sharing(&mut s, "Snare");
    s.flags(snare, true, false);
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), b.strips[0]);
    assert_eq!(
        b.warnings,
        ["Sidechains from Kick no longer hear Snare, which is muted."]
    );
    s.h.undo().unwrap();

    let hat = sharing(&mut s, "Hat");
    s.flags(hat, true, false);
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(
        b.warnings,
        ["Sidechains from Kick no longer hear Snare and Hat, which are muted."]
    );
}

#[test]
fn not_when_another_track_shares_the_channel() {
    let (mut s, kick, strip, slot) = ducked();
    sharing(&mut s, "Snare");
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), strip);
    assert_eq!(b.warnings, [CHECK]);
}

#[test]
fn not_for_regions() {
    let (mut s, kick, strip, slot) = ducked();
    let regions = s.regions(kick);
    let t = s.piece(kick, Some(&regions), strip, 1);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), strip);
    assert_eq!(b.warnings, [CHECK]);
}

#[test]
fn not_when_two_bounced_tracks_share_the_channel() {
    let (mut s, kick, strip, slot) = ducked();
    let snare = sharing(&mut s, "Snare");
    let tracks = vec![s.whole(kick, strip), s.whole(snare, strip)];
    let b = s.bounce(tracks);
    assert_eq!(s.listens_to(slot), strip);
    assert_eq!(b.warnings, [CHECK], "once for the plug-in");
}

#[test]
fn not_when_a_looper_there_holds_loops() {
    let (mut s, kick, strip, slot) = ducked();
    let looper = s.plug(strip, plugin("looper", "Looper"));
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), b.strips[0], "an empty looper is silent");
    s.h.undo().unwrap();

    let media = s.media(96_000);
    s.run(Command::Looper(LooperCmd::AddLayer {
        slot: looper,
        seq: SONG,
        loop_: 0,
        media,
        row: NewLoop {
            unit: LoopUnit::Bars,
            count: 0,
            beats: Some(4),
            frames_exact: 96_000.0,
            rate: 48_000.0,
            bpm: 120.0,
            beats_per_bar: 4,
            offset_beats: 0.0,
            on: true,
            speed: 1.0,
            reversed: false,
        },
    }));
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), strip);
    assert_eq!(b.warnings, [CHECK]);
}

#[test]
fn output_two_replaces_output_two() {
    let (mut s, kick, strip, slot) = ducked();
    let StripKind::Instrument(dest) = s.doc().mixer().strip(strip).unwrap().kind else {
        panic!("no instrument");
    };
    s.mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 2,
        name: "Kick Out 2".into(),
    });
    let kind = StripKind::InstrumentOutput(dest, 2);
    let two = s.doc().mixer().find_kind(kind).unwrap();
    s.mixer(MixerCmd::SetSidechain {
        slot,
        source: Some(two),
    });
    let tracks = vec![s.whole(kick, strip), s.whole(kick, two)];
    let b = s.bounce(tracks);
    assert_eq!(
        s.names(),
        ["Kick", "Kick (bounced)", "Kick Out 2 (bounced)", "Bass"]
    );
    assert_eq!(s.listens_to(slot), b.strips[1]);
    assert_eq!(b.warnings, NONE);
}

#[test]
fn points_for_something_else_are_copied_once() {
    let (mut s, pad, strip, foreign) = with_foreign_moves();
    let StripKind::Instrument(dest) = s.doc().mixer().strip(strip).unwrap().kind else {
        panic!("no instrument");
    };
    s.mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 2,
        name: "Pad Out 2".into(),
    });
    let kind = StripKind::InstrumentOutput(dest, 2);
    let two = s.doc().mixer().find_kind(kind).unwrap();
    let tracks = vec![s.whole(pad, strip), s.whole(pad, two)];
    let b = s.bounce(tracks);
    assert_eq!(s.points(b.lanes[0]).len(), 1 + foreign.len());
    assert_eq!(s.points(b.lanes[1]), []);
}

#[test]
fn several_tracks_are_one_step() {
    let mut s = Song::new();
    let (one, a) = s.own("One");
    let (two, b) = s.own("Two");
    s.own("Three");
    let depth = s.h.undo_depth();
    let want = ["One", "One (bounced)", "Two", "Two (bounced)", "Three"];
    // The order in which they are given does not matter for the places.
    let tracks = vec![s.whole(one, a), s.whole(two, b)];
    for tracks in [tracks.clone(), tracks.into_iter().rev().collect()] {
        s.bounce(tracks);
        assert_eq!(s.names(), want);
        assert_eq!(s.h.undo_depth(), depth + 1);
        s.h.undo().unwrap();
    }
}

/// Pad with a note in bar 1, and Drums with a region of a beat in it.
fn tail_song() -> (Song, LaneId, StripId, LaneId) {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let (dest, _) = s.inst("Drums");
    let drums = s.track("Drums", dest);
    s.run(Command::Region(RegionCmd::Insert {
        seq: SONG,
        lane: drums,
        tick: Tick(0),
        length: Tick(Q),
        name: None,
        events: vec![note(0, 1)],
    }));
    (s, pad, strip, drums)
}

const CUT: &str =
    "Pad (bounced) ends where the song ended, so that the rest of the song plays as before.";

#[test]
fn a_tail_does_not_lengthen_a_fill_loop() {
    let (mut s, pad, strip, drums) = tail_song();
    let end = seq_length(s.doc(), SONG).unwrap();
    assert_eq!(end, Tick(4 * Q));
    // Nothing follows the song's end: the tail stays.
    let t = s.piece(pad, None, strip, 6);
    let b = s.bounce(vec![t]);
    assert_eq!(s.frames(b.lanes[0]), 6 * BEAT);
    assert_eq!(b.warnings, NONE);
    s.h.undo().unwrap();

    let regions = s.regions(drums);
    s.run(Command::Region(RegionCmd::SetLoop {
        regions,
        loop_count: LoopCount::Fill,
    }));
    // A muted track can be unmuted.
    for mute in [false, true] {
        s.flags(drums, mute, false);
        let t = s.piece(pad, None, strip, 6);
        let b = s.bounce(vec![t]);
        assert_eq!(s.frames(b.lanes[0]), 4 * BEAT);
        assert_eq!(b.warnings, [CUT]);
        assert_eq!(seq_length(s.doc(), SONG).unwrap(), end);
        // The file keeps the tail.
        let media = s.doc().media().values().next_back().unwrap();
        assert_eq!(media.length_frames, 6 * BEAT);
        s.h.undo().unwrap();
    }
}

#[test]
fn a_tail_does_not_lengthen_a_pattern_or_a_use_of_the_sequence() {
    let (mut s, pad, strip, drums) = tail_song();
    let pattern = Euclid {
        source: EuclidSource::Own { pitch: 36 },
        ..Euclid::default()
    };
    s.run(Command::Lane(LaneCmd::SetInputFx {
        seq: SONG,
        lane: drums,
        chain: vec![InputFx::new(InputFxKind::Euclidean(pattern))],
    }));
    s.run(Command::Lane(LaneCmd::SetFxActsOn {
        seq: SONG,
        lane: drums,
        acts_on: FxActsOn::Playback,
    }));
    let t = s.piece(pad, None, strip, 6);
    let b = s.bounce(vec![t]);
    assert_eq!(s.frames(b.lanes[0]), 4 * BEAT);
    assert_eq!(b.warnings, [CUT]);

    let (mut s, pad, strip, _) = tail_song();
    s.run(Command::Sequence(SequenceCmd::New { name: "All".into() }));
    let seq = *s.doc().sequences().keys().next_back().unwrap();
    let lane = s.doc().sequence(seq).unwrap().lanes[0].id;
    let events = vec![EventSpec::new(Tick(0), EventBody::reference(SONG))];
    s.run(Command::Event(EventCmd::Insert { seq, lane, events }));
    let t = s.piece(pad, None, strip, 6);
    let b = s.bounce(vec![t]);
    assert_eq!(s.frames(b.lanes[0]), 4 * BEAT);
    assert_eq!(b.warnings, [CUT]);
}

#[test]
fn names_count_up() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let wanted = [(pad, strip)];
    assert_eq!(bounced_names(s.doc(), SONG, &wanted), ["Pad (bounced)"]);
    for _ in 0..2 {
        let t = s.whole(pad, strip);
        s.bounce(vec![t]);
    }
    // Each goes directly below its source.
    assert_eq!(s.names(), ["Pad", "Pad (bounced 2)", "Pad (bounced)"]);
    assert_eq!(bounced_names(s.doc(), SONG, &wanted), ["Pad (bounced 3)"]);

    // Two sources with one name, and a mark that is not the new track's.
    let (other, at) = s.own("Pad (Co-Producer)");
    let wanted = [(pad, strip), (other, at)];
    assert_eq!(
        bounced_names(s.doc(), SONG, &wanted),
        ["Pad (bounced 3)", "Pad (bounced 4)"]
    );
}

#[test]
fn controllers_on_a_shared_instrument_are_named() {
    let mut s = Song::new();
    let (synth, strip) = s.inst("Synth");
    let pad = s.track("Pad", synth);
    let cc = EventBody::Cc { index: 1, value: 0 };
    s.insert(pad, vec![note(0, 1), EventSpec::new(Tick(0), cc)]);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(b.warnings, NONE, "nobody else plays it");
    s.h.undo().unwrap();

    let lead = s.track("Lead", synth);
    s.insert(lead, vec![note(2, 1)]);
    let words = ["Pad's controllers no longer reach Synth, which Lead also plays."];
    let regions = s.regions(pad);
    for regions in [None, Some(&regions[..])] {
        let t = s.piece(pad, regions, strip, 1);
        let b = s.bounce(vec![t]);
        assert_eq!(b.warnings, words);
        s.h.undo().unwrap();
    }
    let arp = s.track("Arp", synth);
    s.insert(arp, vec![note(2, 1)]);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(
        b.warnings,
        ["Pad's controllers no longer reach Synth, which Lead and Arp also play."]
    );
    s.h.undo().unwrap();
    // Those that are bounced too do not need them.
    let tracks = vec![
        s.whole(pad, strip),
        s.whole(lead, strip),
        s.whole(arp, strip),
    ];
    assert_eq!(s.bounce(tracks).warnings, NONE);
}

#[test]
fn only_the_chosen_audio_regions_are_muted() {
    let mut s = Song::new();
    let (dest, _) = s.inst("Unused");
    let vox = s.track("Vox", dest);
    let source = s.media(8 * BEAT);
    s.run(Command::Media(core_model::command::MediaCmd::Add {
        path: source.path,
        sample_rate: 48_000,
        channels: 2,
        length_frames: 8 * BEAT,
        content_hash: None,
        name: None,
        origin: None,
    }));
    let media = *s.doc().media().keys().next().unwrap();
    for beat in [0, 4] {
        s.run(Command::Audio(AudioCmd::Insert {
            seq: SONG,
            lane: vox,
            tick: Tick(beat * Q),
            media,
            source_offset: 0,
            length: BEAT,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
        }));
    }
    let strip = lane_strip(s.doc(), vox).unwrap();
    let ids: Vec<EventId> = s.events(vox).iter().map(|e| e.id).collect();
    let mut t = s.piece(vox, Some(&ids[1..]), strip, 1);
    t.tick = Tick(4 * Q);
    let b = s.bounce(vec![t]);
    let muted: Vec<bool> = s.events(vox).iter().map(|e| e.mute).collect();
    assert_eq!(muted, [false, true]);
    assert_eq!(s.events(b.lanes[0])[0].tick, Tick(4 * Q));
}

#[test]
fn a_bad_track_changes_nothing() {
    let mut s = Song::new();
    let (one, a) = s.own("One");
    let (two, b) = s.own("Two");
    let before = s.doc().clone();
    let (ours, theirs) = (s.regions(one), s.regions(two));
    let good = s.whole(one, a);
    let bad = [
        // No such channel, no such track, and a region of another track.
        s.whole(two, StripId(999)),
        s.whole(LaneId(999), b),
        s.piece(one, Some(&theirs), a, 1),
        s.piece(two, Some(&[EventId(999)]), b, 1),
        // The same source in another way.
        s.piece(one, Some(&ours), a, 1),
        // More than the file has.
        BouncedTrack {
            length: 2 * BEAT,
            ..s.whole(two, b)
        },
    ];
    for bad in bad {
        let depth = s.h.undo_depth();
        let cmd = in_place(vec![good.clone(), bad]);
        assert!(s.try_run(cmd).is_err());
        assert_eq!(*s.doc(), before);
        assert_eq!(s.h.undo_depth(), depth);
    }
}

fn cc(beat: i64) -> EventSpec {
    let body = EventBody::Cc { index: 7, value: 0 };
    EventSpec::new(Tick(beat * Q), body)
}

#[test]
fn the_other_regions_lose_the_controllers() {
    let mut s = Song::new();
    let (synth, strip) = s.inst("Synth");
    let pad = s.track("Pad", synth);
    s.insert(pad, vec![note(0, 1), cc(0)]);
    s.insert(pad, vec![note(8, 1)]);
    let regions = s.regions(pad);
    assert_eq!(regions.len(), 2);
    let t = s.piece(pad, Some(&regions[..1]), strip, 1);
    let words = ["Pad's other regions no longer get the controllers in the bounced ones."];
    assert_eq!(s.bounce(vec![t]).warnings, words);
    s.h.undo().unwrap();
    // The region without controllers, both, and a muted track.
    let t = s.piece(pad, Some(&regions[1..]), strip, 1);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
    s.h.undo().unwrap();
    let t = s.piece(pad, Some(&regions), strip, 1);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
    s.h.undo().unwrap();
    s.flags(pad, true, false);
    let t = s.piece(pad, Some(&regions[..1]), strip, 1);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
}

#[test]
fn a_muted_source_takes_no_controllers_away() {
    let mut s = Song::new();
    let (synth, strip) = s.inst("Synth");
    let (pad, lead) = (s.track("Pad", synth), s.track("Lead", synth));
    s.insert(pad, vec![note(0, 1), cc(0)]);
    s.insert(lead, vec![note(2, 1)]);
    s.flags(pad, true, false);
    let t = s.whole(pad, strip);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
}

#[test]
fn controllers_for_an_external_unit_are_named() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    s.run(Command::Routing(RoutingCmd::AddDestination {
        name: "Reverb Unit".into(),
        kind: DestKind::MidiEndpoint {
            endpoint_ref: "Port 1".into(),
            group: 0,
            channel: 3,
        },
        default_patch: None,
    }));
    let unit = *s.doc().instruments().keys().next_back().unwrap();
    let mut change = cc(0);
    change.dest = Some(unit);
    s.insert(pad, vec![change]);
    let t = s.whole(pad, strip);
    let words = ["Pad's controllers no longer reach Reverb Unit."];
    assert_eq!(s.bounce(vec![t]).warnings, words);
}

/// A sequence with a note on `dest` and points at beat 1, used on `lane` at
/// bar 3.
fn riff(s: &mut Song, lane: LaneId, dest: DestId, targets: &[AutomationTarget]) -> EventId {
    let (seq, inner) = s.sequence("Riff");
    s.run(Command::Lane(LaneCmd::SetDest {
        seq,
        lane: inner,
        dest: Some(dest),
    }));
    let mut events = vec![note(0, 1)];
    events.extend(targets.iter().map(|t| point(1, *t, 0.25)));
    s.insert_in(seq, inner, events);
    s.insert(lane, vec![used(seq, Tick(8 * Q), 0, None)]);
    s.uses(lane)[0]
}

#[test]
fn a_chosen_reference_keeps_its_moves() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let own = AutomationTarget::StripFader(strip);
    let master = AutomationTarget::StripFader(s.doc().mixer().master());
    let dest = s.dest(strip);
    let id = riff(&mut s, pad, dest, &[own, master]);
    let t = s.piece(pad, Some(&[id]), strip, 1);
    let b = s.bounce(vec![t]);
    let got: Vec<_> = s.points(b.lanes[0]).iter().map(|p| (p.0, p.1)).collect();
    let new = AutomationTarget::StripFader(b.strips[0]);
    assert_eq!(got, [new, own, master].map(|t| (9 * Q, t)));
    assert_eq!(b.warnings, NONE);
}

#[test]
fn solo_moves_stay_on_the_old_channel() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    s.own("Bass");
    s.mixer(MixerCmd::SetSolo { strip, solo: true });
    let solo = AutomationTarget::StripSolo;
    s.insert(pad, vec![point(0, solo(strip), 0.0)]);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    let got: Vec<_> = s.points(b.lanes[0]).iter().map(|p| p.1).collect();
    assert_eq!(got, [solo(b.strips[0]), solo(strip)]);
    s.h.undo().unwrap();

    // A muted track's channel whose solo another track turns off: the new
    // track's own points do not play.
    let (moves, _) = s.own("Moves");
    s.insert(moves, vec![point(0, solo(strip), 0.0)]);
    s.flags(pad, true, false);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert!(!s.doc().mixer().strip(b.strips[0]).unwrap().solo);
}

#[test]
fn a_muted_sources_moves_go_to_its_own_track() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let dest = s.dest(strip);
    let alt = s.track("Alt", dest);
    let fader = AutomationTarget::StripFader;
    s.insert(alt, vec![note(0, 1), point(1, fader(strip), 0.2)]);
    s.insert(pad, vec![point(2, fader(strip), 0.6)]);
    s.flags(alt, true, false);
    let tracks = vec![s.whole(pad, strip), s.whole(alt, strip)];
    let b = s.bounce(tracks);
    assert_eq!(b.warnings, NONE);
    let ticks = |i: usize| -> Vec<i64> { s.points(b.lanes[i]).iter().map(|p| p.0).collect() };
    assert_eq!(ticks(0), [2 * Q]);
    assert_eq!(ticks(1), [Q, 2 * Q]);
}

#[test]
fn moves_that_a_solo_silences_are_copied_and_named() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let (moves, _) = s.own("Moves");
    let (more, _) = s.own("More");
    let fader = AutomationTarget::StripFader;
    s.insert(moves, vec![point(1, fader(strip), 0.2)]);
    // The solo silences the source too: nothing changes.
    s.flags(more, false, true);
    let t = s.whole(pad, strip);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
    s.h.undo().unwrap();
    s.flags(more, false, false);

    s.flags(pad, false, true);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.points(b.lanes[0]).len(), 1);
    let words = ["Pad (bounced) follows moves on Moves, which the solo silences."];
    assert_eq!(b.warnings, words);
    s.h.undo().unwrap();
    s.insert(more, vec![point(2, fader(strip), 0.3)]);
    let t = s.whole(pad, strip);
    let words = ["Pad (bounced) follows moves on Moves and More, which the solo silences."];
    assert_eq!(s.bounce(vec![t]).warnings, words);
}

/// Sequence `name` that uses `seq` from beat 4.
fn uses(s: &mut Song, name: &str, seq: SeqId, transpose: i8, length: Option<Tick>) -> SeqId {
    let (all, lane) = s.sequence(name);
    let event = used(seq, Tick(4 * Q), transpose, length);
    s.insert_in(all, lane, vec![event]);
    all
}

fn tempo(s: &mut Song, seq: SeqId, points: &[(i64, u32)]) {
    let at = |(beat, bpm): &(i64, u32)| TempoPoint::hold(Tick(beat * Q), Bpm::whole(*bpm));
    let tempo = TempoMap::new(points.iter().map(at).collect()).unwrap();
    s.run(Command::Sequence(SequenceCmd::SetTempo { seq, tempo }));
}

#[test]
fn a_use_that_the_audio_does_not_follow_is_named() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let bounce = |s: &mut Song| {
        let t = s.whole(pad, strip);
        let b = s.bounce(vec![t]);
        s.h.undo().unwrap();
        b.warnings
    };
    let all = uses(&mut s, "All", SONG, 0, None);
    assert_eq!(bounce(&mut s), NONE);
    // The tempo changes where the pad has ended.
    tempo(&mut s, all, &[(0, 90), (4, 120), (6, 90)]);
    assert_eq!(bounce(&mut s), NONE);
    tempo(&mut s, all, &[(0, 90)]);
    let slow = "All plays Song at another tempo. Pad (bounced) does not follow.";
    assert_eq!(bounce(&mut s), [slow]);

    // A use of the use, and one that takes the transpose back.
    let up = uses(&mut s, "Up", SONG, 5, None);
    let album = uses(&mut s, "Album", up, 0, None);
    uses(&mut s, "Down", up, -5, None);
    tempo(&mut s, album, &[(0, 60)]);
    let words = [
        slow,
        "Up plays Song transposed. Pad (bounced) does not follow.",
        "Album plays Song transposed and at another tempo. Pad (bounced) does not follow.",
    ];
    assert_eq!(bounce(&mut s), words);
}

/// The first track of `seq`.
fn first_lane(s: &Song, seq: SeqId) -> LaneId {
    s.doc().sequence(seq).unwrap().lanes[0].id
}

/// The warnings of a bounce of all of `lane`, which is taken back.
fn told(s: &mut Song, lane: LaneId, strip: StripId) -> Vec<String> {
    let t = s.whole(lane, strip);
    let b = s.bounce(vec![t]);
    s.h.undo().unwrap();
    b.warnings
}

#[test]
fn automation_of_a_using_sequence_is_named() {
    use AutomationTarget as T;
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let (_, other) = s.own("Other");
    let send = AuxSend::new(s.bus("Room"));
    s.mixer(MixerCmd::AddSend { strip, send });
    let insert = s.plug(strip, plugin("gain", "Gain"));
    let dest = s.dest(strip);
    let DestKind::PluginInstrument { slot } = &s.doc().instruments().get(&dest).unwrap().kind
    else {
        panic!("a plug-in");
    };
    let instrument = slot.id;
    let all = uses(&mut s, "All", SONG, 0, None);
    let lane = first_lane(&s, all);
    // The song's own moves are copied or in the file, and another channel's
    // do not matter.
    s.insert(pad, vec![point(0, T::StripFader(strip), 0.5)]);
    s.insert_in(all, lane, vec![point(0, T::StripFader(other), 0.5)]);
    assert_eq!(told(&mut s, pad, strip), NONE);
    let words = ["All has automation of its own for Pad's channel. Pad (bounced) does not follow."];
    for target in [
        T::StripFader(strip),
        T::StripPan(strip),
        T::StripMute(strip),
        T::StripSolo(strip),
        T::SendLevel(strip, SendIndex(0)),
        T::PluginParam(insert, ParamId(0)),
        T::PluginParam(instrument, ParamId(0)),
    ] {
        s.insert_in(all, lane, vec![point(0, target, 0.5)]);
        assert_eq!(told(&mut s, pad, strip), words, "{target:?}");
        s.h.undo().unwrap();
    }
    assert_eq!(told(&mut s, pad, strip), NONE);
}

/// An instrument's outputs have faders of their own, and share its settings.
#[test]
fn automation_of_one_output_names_its_track_only() {
    let (mut s, kick, strip, _) = ducked();
    let dest = s.dest(strip);
    s.mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 2,
        name: "Kick Out 2".into(),
    });
    let two = StripKind::InstrumentOutput(dest, 2);
    let two = s.doc().mixer().find_kind(two).unwrap();
    let DestKind::PluginInstrument { slot } = &s.doc().instruments().get(&dest).unwrap().kind
    else {
        panic!("a plug-in");
    };
    let knob = AutomationTarget::PluginParam(slot.id, ParamId(0));
    let all = uses(&mut s, "All", SONG, 0, None);
    let lane = first_lane(&s, all);
    let has = "All has automation of its own for Kick's channel.";
    for (target, names) in [
        (
            AutomationTarget::StripFader(two),
            "Kick Out 2 (bounced) does not follow.",
        ),
        (
            knob,
            "Kick (bounced) and Kick Out 2 (bounced) do not follow.",
        ),
    ] {
        s.insert_in(all, lane, vec![point(0, target, 0.5)]);
        let tracks = vec![s.whole(kick, strip), s.whole(kick, two)];
        let b = s.bounce(tracks);
        assert!(
            b.warnings.contains(&format!("{has} {names}")),
            "{:?}",
            b.warnings
        );
        s.h.undo().unwrap();
        s.h.undo().unwrap();
    }
}

#[test]
fn a_key_from_a_using_sequence_is_named() {
    let (mut s, _, kick, slot) = ducked();
    let bass = s.doc().sequence(SONG).unwrap().lanes[1].id;
    let strip = lane_strip(s.doc(), bass).unwrap();
    let all = uses(&mut s, "All", SONG, 0, None);
    let (lane, dest) = (first_lane(&s, all), s.dest(kick));
    assert_eq!(told(&mut s, bass, strip), NONE);
    s.run(Command::Lane(LaneCmd::SetDest {
        seq: all,
        lane,
        dest: Some(dest),
    }));
    assert_eq!(told(&mut s, bass, strip), NONE);
    s.insert_in(all, lane, vec![note(1, 1)]);
    let key =
        ["All has a sidechain key of its own for Bass's channel. Bass (bounced) does not follow."];
    assert_eq!(told(&mut s, bass, strip), key);
    let fader = point(0, AutomationTarget::StripFader(strip), 0.5);
    s.insert_in(all, lane, vec![fader]);
    let both = [
        "All has automation and a sidechain key of its own for Bass's channel. \
         Bass (bounced) does not follow.",
    ];
    assert_eq!(told(&mut s, bass, strip), both);
    s.h.undo().unwrap();
    // A plug-in that is bypassed hears nothing.
    let bypass = true;
    s.mixer(MixerCmd::SetBypass { slot, bypass });
    assert_eq!(told(&mut s, bass, strip), NONE);
}

#[test]
fn several_using_sequences_make_one_line() {
    let mut s = Song::new();
    let (pad, a) = s.own("Pad");
    let (bass, b) = s.own("Bass");
    let fader = |strip| point(0, AutomationTarget::StripFader(strip), 0.5);
    for name in ["All", "Live", "Plain"] {
        let seq = uses(&mut s, name, SONG, 0, None);
        if name != "Plain" {
            let lane = first_lane(&s, seq);
            s.insert_in(seq, lane, vec![fader(a), fader(b)]);
        }
    }
    let words = [
        "All and Live have automation of their own for Pad's channel. \
         Pad (bounced) does not follow.",
    ];
    assert_eq!(told(&mut s, pad, a), words);
    let tracks = vec![s.whole(pad, a), s.whole(bass, b)];
    let words = [
        "All and Live have automation of their own for the channels of Pad and Bass. \
         Pad (bounced) and Bass (bounced) do not follow.",
    ];
    assert_eq!(s.bounce(tracks).warnings, words);
}

#[test]
fn drums_and_audio_need_no_transpose() {
    let mut s = Song::new();
    let (dest, strip) = s.inst("Kit");
    let kit = s.track("Kit", dest);
    s.run(Command::Drum(DrumCmd::MarkDrumLane {
        seq: SONG,
        lane: kit,
        drum: true,
    }));
    s.insert(kit, vec![note(0, 1)]);
    let t = s.whole(kit, strip);
    let b = s.bounce(vec![t]);
    uses(&mut s, "Up", SONG, 5, None);
    let t = s.whole(kit, strip);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
    // One audio region starts where it did at any tempo, two do not.
    let (new, from) = (b.lanes[0], b.strips[0]);
    let all = uses(&mut s, "All", SONG, 0, None);
    tempo(&mut s, all, &[(0, 60)]);
    let audio = |s: &mut Song| {
        let t = s.whole(new, from);
        let b = s.bounce(vec![t]);
        s.h.undo().unwrap();
        b.warnings
    };
    assert_eq!(audio(&mut s), NONE);
    let media = *s.doc().media().keys().next().unwrap();
    s.run(Command::Audio(AudioCmd::Insert {
        seq: SONG,
        lane: new,
        tick: Tick(2 * Q),
        media,
        source_offset: 0,
        length: BEAT,
        gain_db: 0.0,
        fade_in: Fade::default(),
        fade_out: Fade::default(),
    }));
    let words = ["All plays Song at another tempo. Kit (bounced) (bounced) does not follow."];
    assert_eq!(audio(&mut s), words);
}

#[test]
fn a_use_without_the_midi_effects_is_named() {
    // Only the song that plays runs its tracks' effects.
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    s.run(Command::Lane(LaneCmd::SetInputFx {
        seq: SONG,
        lane: pad,
        chain: vec![InputFx::new(InputFxKind::Euclidean(Euclid::default()))],
    }));
    s.run(Command::Lane(LaneCmd::SetFxActsOn {
        seq: SONG,
        lane: pad,
        acts_on: FxActsOn::Playback,
    }));
    uses(&mut s, "All", SONG, 0, None);
    let t = s.whole(pad, strip);
    let words = ["All plays Song without its MIDI effects. Pad (bounced) does not follow."];
    assert_eq!(s.bounce(vec![t]).warnings, words);
}

#[test]
fn a_tail_that_is_cut_is_named() {
    let (mut s, pad, strip, _) = tail_song();
    let four = Tick(4 * Q);
    let bounce = |s: &mut Song, beats| {
        let t = s.piece(pad, None, strip, beats);
        let b = s.bounce(vec![t]);
        assert_eq!(s.frames(b.lanes[0]), beats * BEAT);
        s.h.undo().unwrap();
        b.warnings
    };
    s.run(Command::Sequence(SequenceCmd::SetLength {
        seq: SONG,
        length: SeqLength::Locked(four),
    }));
    let end = "Pad (bounced) is cut where the song ends.";
    assert_eq!(bounce(&mut s, 6), [end]);
    assert_eq!(bounce(&mut s, 4), NONE);
    // A use for the whole length adds nothing to that.
    uses(&mut s, "All", SONG, 0, None);
    assert_eq!(bounce(&mut s, 6), [end]);
    s.run(Command::Sequence(SequenceCmd::SetLength {
        seq: SONG,
        length: SeqLength::Derived,
    }));
    let all = SeqId(1);
    s.run(Command::Sequence(SequenceCmd::Delete {
        seq: all,
        delete_references: true,
    }));

    let short = uses(&mut s, "Short", SONG, 0, Some(four));
    let cut = "Short plays Song cut short. Pad (bounced) is cut off there.";
    assert_eq!(bounce(&mut s, 6), [cut]);
    assert_eq!(bounce(&mut s, 4), NONE);
    tempo(&mut s, short, &[(0, 60)]);
    let both = "Short plays Song at another tempo and cut short. Pad (bounced) does not follow. Pad (bounced) is cut off there.";
    assert_eq!(bounce(&mut s, 9), [both]);
}

#[test]
fn a_start_before_bar_1_plays_once_in_a_repeated_use() {
    let (mut s, pad, strip) = pickup_song();
    let (all, lane) = s.sequence("All");
    let mut twice = used(SONG, Tick(4 * Q), 0, None);
    if let EventBody::Reference { loop_count, .. } = &mut twice.body {
        *loop_count = LoopCount::Count(2);
    }
    s.insert_in(all, lane, vec![twice]);
    let mut t = s.piece(pad, None, strip, 3);
    t.tick = Tick(-Q);
    let words =
        ["All repeats Song. Pad (bounced) starts before bar 1, so it plays only the first time."];
    assert_eq!(s.bounce(vec![t]).warnings, words);
}

#[test]
fn not_when_another_sequence_plays_through_the_channel() {
    let (mut s, kick, strip, slot) = ducked();
    // A use of the song plays Kick only through the song.
    uses(&mut s, "All", SONG, 0, None);
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!((s.listens_to(slot), b.warnings), (b.strips[0], NONE));
    s.h.undo().unwrap();

    let (other, lane) = s.sequence("Other");
    let dest = Some(s.dest(strip));
    s.run(Command::Lane(LaneCmd::SetDest {
        seq: other,
        lane,
        dest,
    }));
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), b.strips[0], "nothing plays there");
    s.h.undo().unwrap();
    s.insert_in(other, lane, vec![note(0, 1)]);
    let t = s.whole(kick, strip);
    let b = s.bounce(vec![t]);
    assert_eq!(s.listens_to(slot), strip);
    assert_eq!(b.warnings, [CHECK]);
}

#[test]
fn moves_repeat_with_a_looped_track_and_keep_the_songs_edges() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    s.run(Command::Sequence(SequenceCmd::SetStartOffset {
        seq: SONG,
        offset: Tick(Q),
    }));
    let (last, _) = s.own("Last");
    s.insert(last, vec![note(6, 1)]);
    s.run(Command::Lane(LaneCmd::SetLength {
        seq: SONG,
        lane: pad,
        length: Some(Tick(3 * Q)),
        looped: true,
        locked: false,
    }));
    let fader = AutomationTarget::StripFader;
    s.insert(
        pad,
        vec![point(-1, fader(strip), 0.1), point(1, fader(strip), 0.2)],
    );
    let end = seq_length(s.doc(), SONG).unwrap();
    assert_eq!(end, Tick(8 * Q));
    s.insert(last, vec![point(8, fader(strip), 0.3)]);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    let got: Vec<_> = s.points(b.lanes[0]).iter().map(|p| p.0 / Q).collect();
    assert_eq!(got, [-1, 1, 4, 7, 8]);
}

#[test]
fn three_sources_in_any_order_keep_their_places() {
    let mut s = Song::new();
    let of: Vec<_> = ["One", "Two", "Three"].map(|n| s.own(n)).into();
    let want = [
        "One",
        "One (bounced)",
        "Two",
        "Two (bounced)",
        "Three",
        "Three (bounced)",
    ];
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let tracks = order.map(|i| s.whole(of[i].0, of[i].1)).into();
        s.bounce(tracks);
        assert_eq!(s.names(), want);
        s.h.undo().unwrap();
    }
}

/// Numbers from a fixed seed.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n
    }

    /// Once in `n` times.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// A song with shared channels, mutes, solos, references and moves on
/// several tracks.
fn any_song(dice: &mut Dice) -> Song {
    let mut s = Song::new();
    let insts: Vec<_> = ["A", "B", "C"].map(|n| s.inst(n)).into();
    let bus = s.bus("Bus");
    s.run(Command::Groups(GroupCmd::NewVca {
        name: "All".into(),
        colour: Swatch::Red,
        members: vec![insts[0].1],
    }));
    let vca = *s.doc().mixer().vcas().keys().next().unwrap();
    let mut targets = vec![
        AutomationTarget::StripFader(s.doc().mixer().master()),
        AutomationTarget::StripFader(bus),
        AutomationTarget::VcaFader(vca),
    ];
    for (dest, strip) in insts.clone() {
        let send = AuxSend::new(bus);
        s.mixer(MixerCmd::AddSend { strip, send });
        let solo = dice.one_in(5);
        s.mixer(MixerCmd::SetSolo { strip, solo });
        let slot = s.plug(strip, plugin("delay", "Delay"));
        targets.extend([
            AutomationTarget::StripFader(strip),
            AutomationTarget::StripPan(strip),
            AutomationTarget::StripMute(strip),
            AutomationTarget::StripSolo(strip),
            AutomationTarget::SendLevel(strip, SendIndex(0)),
            AutomationTarget::PluginParam(slot, ParamId(1)),
            AutomationTarget::VelocityScale(dest),
        ]);
    }
    let events = |dice: &mut Dice| {
        let mut out: Vec<EventSpec> = Vec::new();
        for _ in 0..dice.below(3) {
            out.push(note(dice.below(8) as i64, 1));
        }
        for _ in 0..dice.below(7) {
            let value = dice.below(9) as f64 / 8.0;
            out.push(point(dice.below(8) as i64, dice.pick(&targets), value));
        }
        out
    };
    let (riff, first) = s.sequence("Riff");
    let r = s.run(Command::Lane(LaneCmd::Add {
        seq: riff,
        name: "Second".into(),
        index: None,
    }));
    let AnyId::Lane(second) = r.created[0] else {
        panic!("no track");
    };
    let mut inner = Vec::new();
    for lane in [first, second] {
        let dest = Some(dice.pick(&insts).0);
        s.run(Command::Lane(LaneCmd::SetDest {
            seq: riff,
            lane,
            dest,
        }));
        let events = events(dice);
        inner.extend(events.iter().filter_map(|e| match e.body {
            EventBody::Automation { target, .. } => Some((e.tick, target)),
            _ => None,
        }));
        s.insert_in(riff, lane, events);
        s.run(Command::Lane(LaneCmd::SetFlags {
            seq: riff,
            lane,
            mute: Some(dice.one_in(5)),
            solo: Some(dice.one_in(5)),
            arm: None,
        }));
    }
    for i in 0..5 {
        let lane = s.track(&format!("Track {i}"), dice.pick(&insts).0);
        s.insert(lane, events(dice));
        for k in 0..dice.below(3) as i64 {
            // On the beat its moves can meet the track's own.
            let off = if dice.one_in(2) { 0 } else { k + 1 };
            let tick = Tick(dice.below(3) as i64 * 4 * Q + off);
            s.insert(lane, vec![used(riff, tick, 0, None)]);
            if off == 0 && !inner.is_empty() {
                let (at, target) = dice.pick(&inner);
                let body = EventBody::automation(target, dice.below(9) as f64 / 8.0);
                s.insert(lane, vec![EventSpec::new(tick + at, body)]);
            }
        }
        s.flags(lane, dice.one_in(4), dice.one_in(5));
    }
    s
}

/// A few tracks of `s`, whole or in part, on every channel each sounds on.
fn any_bounce(s: &mut Song, dice: &mut Dice) -> Vec<BouncedTrack> {
    let lanes: Vec<LaneId> = {
        let lanes = &s.doc().sequence(SONG).unwrap().lanes;
        lanes.iter().map(|l| l.id).collect()
    };
    let mut out = Vec::new();
    for lane in lanes {
        if !dice.one_in(2) {
            continue;
        }
        let mut chosen = s.regions(lane);
        chosen.extend(s.uses(lane));
        chosen.retain(|_| dice.one_in(2));
        let part = Part {
            lane,
            regions: (dice.one_in(2) && !chosen.is_empty())
                .then(|| chosen.iter().copied().collect()),
        };
        let heard = audible_copy(s.doc(), SONG, std::slice::from_ref(&part));
        let channels = taken(&heard, SONG, &part, &plays(&heard)).channels;
        for c in channels {
            let beats = 1 + dice.below(20) as u64;
            let mut t = s.piece(lane, None, c.strip, beats);
            t.part = part.clone();
            out.push(t);
        }
    }
    out
}

#[test]
fn whatever_moves_otherwise_has_a_sentence() {
    let mut dice = Dice(0x5EED_0B0E_C0DE_0004);
    let (mut bounced, mut in_part, mut said, mut swaps) = (0, 0, 0, 0);
    for _ in 0..400 {
        let mut s = any_song(&mut dice);
        for _ in 0..3 {
            let tracks = any_bounce(&mut s, &mut dice);
            if tracks.is_empty() {
                continue;
            }
            let before = s.doc().clone();
            bounced += 1;
            in_part += usize::from(tracks.iter().any(|t| t.part.regions.is_some()));
            // Checks every move in the song.
            let b = s.bounce(tracks);
            let follows = |w: &String| w.contains(" follows moves on ");
            said += usize::from(b.warnings.iter().any(follows));
            let swap = |w: &String| w.contains(" has two moves of ");
            swaps += usize::from(b.warnings.iter().any(swap));
            s.h.undo().unwrap();
            assert_eq!(*s.doc(), before);
        }
    }
    let counts = [bounced, in_part, said, swaps];
    let least = [800, 200, 50, 10];
    assert!(
        counts.iter().zip(least).all(|(n, min)| *n > min),
        "{counts:?}"
    );
}

#[test]
fn two_moves_on_one_tick_are_named() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let master = AutomationTarget::StripFader(s.doc().mixer().master());
    let dest = s.dest(strip);
    // The reference plays 0.25 at 3.2.
    let id = riff(&mut s, pad, dest, &[master]);
    let bounce = |s: &mut Song| {
        let t = s.piece(pad, Some(&[id]), strip, 1);
        let b = s.bounce(vec![t]);
        s.h.undo().unwrap();
        b.warnings
    };
    s.insert(pad, vec![point(8, master, 0.75)]);
    assert_eq!(bounce(&mut s), NONE, "another tick");
    s.insert(pad, vec![point(9, master, 0.25)]);
    assert_eq!(bounce(&mut s), NONE, "the same value");
    s.h.undo().unwrap();
    s.insert(pad, vec![point(9, master, 0.75)]);
    let counts = "Pad has two moves of Master's fader at 3.2. The one in the reference now counts.";
    assert_eq!(bounce(&mut s), [counts]);
    // All of the track keeps the order.
    let t = s.whole(pad, strip);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
    s.h.undo().unwrap();
    // Another track decides the value on that tick, before and after.
    let (last, _) = s.own("Last");
    s.insert(last, vec![point(9, master, 0.5)]);
    let goes =
        "Pad has two moves of Master's fader at 3.2. The one in the reference now comes last.";
    assert_eq!(bounce(&mut s), [goes], "the way there changes");
}

#[test]
fn moves_on_one_tick_that_nobody_hears_are_not_named() {
    let mut s = Song::new();
    let (dest, strip) = s.inst("Pad");
    let pad = s.track("Pad", dest);
    let fader = AutomationTarget::StripFader(strip);
    let id = riff(&mut s, pad, dest, &[fader]);
    s.insert(pad, vec![point(9, fader, 0.75)]);
    // Nothing is left on the old channel, and the new one keeps the order.
    let t = s.piece(pad, Some(&[id]), strip, 1);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
}

/// Song starts a beat before bar 1.
fn pickup_song() -> (Song, LaneId, StripId) {
    let mut s = Song::new();
    let (dest, strip) = s.inst("Pad");
    let pad = s.track("Pad", dest);
    s.run(Command::Sequence(SequenceCmd::SetStartOffset {
        seq: SONG,
        offset: Tick(Q),
    }));
    s.insert(pad, vec![note(-1, 1), note(1, 1)]);
    (s, pad, strip)
}

#[test]
fn a_start_before_bar_1_counts_only_where_it_does_not_play() {
    let twice = |seq, beat: i64| {
        let mut e = used(seq, Tick(beat * Q), 0, None);
        if let EventBody::Reference { loop_count, .. } = &mut e.body {
            *loop_count = LoopCount::Count(2);
        }
        e
    };
    let bounce = |s: &mut Song, pad, strip| {
        let mut t = s.piece(pad, None, strip, 3);
        t.tick = Tick(-Q);
        let b = s.bounce(vec![t]);
        s.h.undo().unwrap();
        b.warnings
    };
    // One long note from before bar 1 played only the first time before, too.
    let (mut s, pad, strip) = pickup_song();
    s.h.undo().unwrap();
    s.insert(pad, vec![note(-1, 3)]);
    let (all, lane) = s.sequence("All");
    s.insert_in(all, lane, vec![twice(SONG, 4)]);
    assert_eq!(bounce(&mut s, pad, strip), NONE);

    // The use of the use repeats with the song at beat 4: it plays twice.
    let (mut s, pad, strip) = pickup_song();
    let up = uses(&mut s, "Up", SONG, 0, None);
    let (album, lane) = s.sequence("Album");
    s.insert_in(album, lane, vec![twice(up, 0)]);
    assert_eq!(bounce(&mut s, pad, strip), NONE);

    // At the start of Up it does not play there, and not again in Album.
    let (mut s, pad, strip) = pickup_song();
    let (up, lane) = s.sequence("Up");
    s.insert_in(up, lane, vec![used(SONG, Tick(0), 0, None)]);
    let never =
        "Up plays Song from bar 1. Pad (bounced) starts before bar 1, so it does not play there.";
    assert_eq!(bounce(&mut s, pad, strip), [never]);
    let (album, lane) = s.sequence("Album");
    s.insert_in(album, lane, vec![twice(up, 4)]);
    // Up has no room before its own start, so Album never plays it either.
    let album = never.replace("Up", "Album");
    assert_eq!(bounce(&mut s, pad, strip), [never.to_string(), album]);

    // Two uses, of which only the second has room for it.
    let (mut s, pad, strip) = pickup_song();
    let (all, lane) = s.sequence("All");
    s.insert_in(
        all,
        lane,
        vec![
            used(SONG, Tick(0), 0, None),
            used(SONG, Tick(8 * Q), 0, None),
        ],
    );
    let some =
        "All repeats Song. Pad (bounced) starts before bar 1, so it does not play every time.";
    assert_eq!(bounce(&mut s, pad, strip), [some]);
}

#[test]
fn effects_that_the_part_does_not_go_through_are_not_named() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    let (dest, other) = s.inst("Other");
    let id = riff(&mut s, pad, dest, &[]);
    s.run(Command::Lane(LaneCmd::SetInputFx {
        seq: SONG,
        lane: pad,
        chain: vec![InputFx::new(InputFxKind::Euclidean(Euclid::default()))],
    }));
    s.run(Command::Lane(LaneCmd::SetFxActsOn {
        seq: SONG,
        lane: pad,
        acts_on: FxActsOn::Playback,
    }));
    uses(&mut s, "All", SONG, 0, None);
    let t = s.piece(pad, Some(&[id]), other, 1);
    assert_eq!(s.bounce(vec![t]).warnings, NONE);
    s.h.undo().unwrap();
    // Of the whole track, only the channel with the effects.
    let tracks = vec![s.whole(pad, strip), s.whole(pad, other)];
    let words = ["All plays Song without its MIDI effects. Pad (bounced) does not follow."];
    assert_eq!(s.bounce(tracks).warnings, words);
}

#[test]
fn controllers_after_the_last_note_are_not_missed() {
    let mut s = Song::new();
    let (synth, strip) = s.inst("Synth");
    let (pad, lead) = (s.track("Pad", synth), s.track("Lead", synth));
    s.insert(pad, vec![note(0, 2)]);
    s.insert(pad, vec![note(8, 1), cc(8)]);
    s.insert(lead, vec![note(4, 4)]);
    let second = s.regions(pad)[1];
    let bounce = |s: &mut Song| {
        let t = s.piece(pad, Some(&[second]), strip, 1);
        let b = s.bounce(vec![t]);
        s.h.undo().unwrap();
        b.warnings
    };
    assert_eq!(bounce(&mut s), NONE);
    // A note that still sounds at the controller hears it.
    s.insert(lead, vec![note(7, 2)]);
    let words = ["Pad's controllers no longer reach Synth, which Lead also plays."];
    assert_eq!(bounce(&mut s), words);
}

// Locked and hidden tracks.

/// Its mute is free, and nothing else on it changes.
#[test]
fn a_locked_track_bounces_whole() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    s.insert(
        pad,
        vec![point(0, AutomationTarget::StripFader(strip), 0.5)],
    );
    s.flags(pad, false, true);
    s.lock(&[pad]);
    let events = s.events(pad);
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    let lane = |l| s.doc().lane(SONG, l).unwrap();
    let (old, new) = (lane(pad), lane(b.lanes[0]));
    assert!(old.mute && !old.solo && old.locked);
    assert!(new.solo && !new.mute && !new.locked);
    assert_eq!(s.events(pad), events);
    assert_eq!(s.points(b.lanes[0]).len(), 1, "its fader move is copied");
}

#[test]
fn regions_of_a_locked_track_are_refused() {
    let mut s = Song::new();
    let (pad, pad_strip) = s.own("Pad");
    let (vox, vox_strip) = s.own("Vox");
    s.insert(pad, vec![note(8, 1)]);
    let (on_pad, on_vox) = (s.regions(pad), s.regions(vox));
    assert_eq!(on_pad.len(), 2);
    // Its mute would change nothing, and it is refused all the same.
    s.run(Command::Event(EventCmd::SetMute {
        events: on_pad[1..].to_vec(),
        mute: true,
    }));
    s.lock(&[pad]);
    let free = s.piece(vox, Some(&on_vox), vox_strip, 1);
    let before = s.doc().clone();
    let locked = ModelError::TrackLocked { name: "Pad".into() };
    for regions in [&on_pad[..1], &on_pad[1..]] {
        let t = s.piece(pad, Some(regions), pad_strip, 1);
        for tracks in [vec![t.clone()], vec![free.clone(), t]] {
            assert_eq!(s.try_run(in_place(tracks)).unwrap_err(), locked);
            assert_eq!(*s.doc(), before);
        }
    }
    // The locked track whole, beside regions of another.
    let whole = s.whole(pad, pad_strip);
    s.bounce(vec![whole, free]);
}

/// A lock leaves plug-ins alone, so a sidechain is switched as on any track:
/// one on a locked track, and one from a locked track.
#[test]
fn a_sidechain_on_a_locked_track_follows_the_lock_rule() {
    for lock in [1, 0] {
        let (mut s, kick, strip, slot) = ducked();
        let locked = s.doc().sequence(SONG).unwrap().lanes[lock].id;
        s.lock(&[locked]);
        let t = s.whole(kick, strip);
        let b = s.bounce(vec![t]);
        assert_eq!(s.listens_to(slot), b.strips[0], "{lock}");
        assert_eq!(b.warnings, NONE, "{lock}");
    }
}

#[test]
fn the_new_track_of_a_hidden_source_is_shown() {
    let mut s = Song::new();
    let (pad, strip) = s.own("Pad");
    s.run(Command::Lane(LaneCmd::SetHidden {
        seq: SONG,
        lanes: vec![pad],
        hidden: true,
    }));
    let t = s.whole(pad, strip);
    let b = s.bounce(vec![t]);
    assert!(s.doc().lane(SONG, pad).unwrap().hidden);
    assert!(!s.doc().lane(SONG, b.lanes[0]).unwrap().hidden);
}
