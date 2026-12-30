//! Bounce in Place: finished files become tracks below their sources, each
//! with a copy of the channel it was taken from, in one undo step.

use core_model::automation::{AutomationMode, AutomationTarget, SendIndex, fader_norm};
use core_model::command::bounce::bounced_names;
use core_model::command::{
    AudioCmd, BounceCmd, BouncedTrack, Command, EventCmd, GroupCmd, LaneCmd, LooperCmd, MixerCmd,
    NewLoop, NewMedia, RegionCmd, Report, RoutingCmd, SequenceCmd,
};
use core_model::document::{DestKind, Document, MediaOrigin};
use core_model::event::{Event, EventBody, EventSpec, Fade, LoopCount};
use core_model::groups::MAX_MEMBERS;
use core_model::history::History;
use core_model::ids::{AnyId, DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use core_model::input_fx::{Euclid, EuclidSource, InputFx, InputFxKind};
use core_model::lane::FxActsOn;
use core_model::looper::LoopUnit;
use core_model::marks::lane_strip;
use core_model::mixer::{AuxSend, Output, ParamId, PluginFormat, PluginRef, StripKind, Swatch};
use core_model::query::bounced::Part;
use core_model::query::seq_length;
use core_model::rules::validate;
use core_model::selection::ViewFilter;
use core_model::shape::SegmentShape;
use core_model::time::{PPQ, Tick};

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

    #[track_caller]
    fn bounce(&mut self, tracks: Vec<BouncedTrack>) -> Bounced {
        let r = self.run(in_place(tracks));
        let lanes = r.created.iter().filter_map(|id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        let lanes: Vec<LaneId> = lanes.collect();
        Bounced {
            strips: lanes
                .iter()
                .map(|l| lane_strip(self.doc(), *l).unwrap())
                .collect(),
            lanes,
            warnings: r.warnings,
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
    assert_eq!(got, of(b.strips[0]));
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

const CUT: &str = "Pad (bounced) ends where the song ended, so that other tracks play as before.";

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
