//! Locked tracks (tap tempo, hide and lock plan Task 4): a command that
//! would change one is refused whole, every command has a case here, and
//! every other way the model changes a track is known.

use core_model::automation::{AutomationMode, AutomationTarget};
use core_model::command::drum::DrumHit;
use core_model::command::{
    AudioCmd, AutomationWrite, BounceCmd, BouncedTrack, Command, Context, CrossfadeLength, DrumCmd,
    EventCmd, FadeEdge, GroupCmd, LaneCmd, LaneRecord, LoopChange, LoopCopy, LoopTrack, LooperCmd,
    MediaCmd, MediaSwap, MixerCmd, NewLoop, NewMedia, PasteEvent, PasteTrack, PatternCmd,
    RecordPass, RecordedContent, ReferenceCmd, RegionCmd, RoutingCmd, RowChange, SequenceCmd,
    SettingsCmd, apply, apply_in,
};
use core_model::document::{
    ClickSettings, DestKind, Document, DocumentRepr, MediaOrigin, MidiMix, SongInfo,
};
use core_model::error::ModelError;
use core_model::event::{Event, EventBody, EventSpec, Fade, FadeShape, LoopCount, PerNoteKind};
use core_model::format::AudioFormat;
use core_model::history::History;
use core_model::ids::{
    AnyId, DestId, DrumRowId, EventId, GroupId, LaneId, MediaId, OutputPathId, PluginInstanceId,
    SeqId, StepRowId, StripId, TakeId, VcaId,
};
use core_model::input_fx::{InputFx, InputFxKind};
use core_model::lane::{FxActsOn, InputChannels, Lane, LaneInput, MonitorMode, QuantizeSpec};
use core_model::learn::{LearnKind, LearnMap, LearnMode, LearnSource};
use core_model::lock::{LockRule, blocks_automation, rule};
use core_model::looper::{LoopStopAt, LoopUnit};
use core_model::meter::{Meter, MeterEntry, MeterMap};
use core_model::mixer::{AuxSend, Output, ParamId, PluginFormat, PluginRef, StripKind, Swatch};
use core_model::modify::Modify;
use core_model::mpe::MpeConfig;
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::query::bounced::Part;
use core_model::rule::{Rule, SelectMode};
use core_model::rules::validate;
use core_model::selection::{Selection, ViewFilter};
use core_model::sequence::{GeneratorParams, KeySlot, LoopRange, Marker, SeqKind, SeqLength};
use core_model::shape::SegmentShape;
use core_model::tempo::{Bpm, TempoMap};
use core_model::thin::Thinning;
use core_model::time::{PPQ, Tick};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const Q: i64 = PPQ;
/// The sequence most of the song is in.
const MAIN: SeqId = SeqId(0);
/// Used by Bass and Keys.
const INNER: SeqId = SeqId(1);
/// Used by Keys.
const RIFF: SeqId = SeqId(2);
/// Used by nothing.
const SPARE: SeqId = SeqId(3);

// ---------------------------------------------------------------- the song

/// A MIDI track with two takes, drum rows, two regions, a pattern, a use of
/// another sequence and automation.
struct Midi {
    lane: LaneId,
    other_take: TakeId,
    rows: [DrumRowId; 2],
    regions: [EventId; 2],
    /// Its region, and its rows.
    pattern: (EventId, Vec<StepRowId>),
    notes: Vec<EventId>,
    cc: EventId,
    points: Vec<EventId>,
    reference: EventId,
    /// What its points drive.
    target: AutomationTarget,
}

/// An audio track with two takes, recording a synth's return: `b` starts
/// inside `a` and crosses it.
struct Audio {
    lane: LaneId,
    other_take: TakeId,
    a: EventId,
    b: EventId,
    media: MediaId,
}

struct Song {
    doc: Document,
    /// Unlocked; plays the synth whose return Vox records.
    lead: LaneId,
    lead_note: EventId,
    /// Locked.
    bass: Midi,
    keys: Midi,
    /// Locked.
    vox: Audio,
    gtr: Audio,
    /// Locked, armed, and Co-Producer's: "Pad (Co-Producer)".
    pad: LaneId,
    inner_note: EventId,
    dests: [DestId; 4],
    outs: [OutputPathId; 3],
    media: [MediaId; 4],
    buses: [StripId; 2],
    insert: PluginInstanceId,
    looper: PluginInstanceId,
    group: GroupId,
    vca: VcaId,
}

/// Runs commands on a document and hands out the IDs they made.
struct Maker(Document);

impl Maker {
    fn run(&mut self, c: Command) -> Vec<AnyId> {
        let a = apply(&self.0, &c).unwrap_or_else(|e| panic!("{c:?}: {e}"));
        self.0 = a.doc;
        a.report.created
    }

    fn lane(&mut self, name: &str) -> LaneId {
        let made = self.run(Command::Lane(LaneCmd::Add {
            seq: MAIN,
            name: name.into(),
            index: None,
        }));
        match made[0] {
            AnyId::Lane(l) => l,
            _ => panic!("no lane"),
        }
    }

    fn dest(&mut self, name: &str, kind: DestKind) -> DestId {
        let made = self.run(Command::Routing(RoutingCmd::AddDestination {
            name: name.into(),
            kind,
            default_patch: None,
        }));
        match made[0] {
            AnyId::Dest(d) => d,
            _ => panic!("no destination"),
        }
    }

    fn output(&mut self, name: &str) -> OutputPathId {
        let made = self.run(Command::Routing(RoutingCmd::AddOutput {
            name: name.into(),
            reference: name.into(),
        }));
        match made[0] {
            AnyId::Output(o) => o,
            _ => panic!("no output"),
        }
    }

    fn media(&mut self, n: usize) -> MediaId {
        let made = self.run(Command::Media(MediaCmd::Add {
            path: format!("Media/m{n}.caf"),
            sample_rate: 44_100,
            channels: 2,
            length_frames: 441_000,
            content_hash: None,
            name: None,
            origin: None,
        }));
        match made[0] {
            AnyId::Media(m) => m,
            _ => panic!("no media"),
        }
    }

    fn bus(&mut self, name: &str) -> StripId {
        let made = self.run(Command::Mixer(MixerCmd::AddBus {
            name: name.into(),
            index: None,
        }));
        match made[0] {
            AnyId::Strip(s) => s,
            _ => panic!("no strip"),
        }
    }

    fn plugin(&mut self, strip: StripId, plugin: PluginRef) -> PluginInstanceId {
        let made = self.run(Command::Mixer(MixerCmd::AddInsert {
            strip,
            index: None,
            plugin,
        }));
        match made[0] {
            AnyId::Plugin(p) => p,
            _ => panic!("no plug-in"),
        }
    }

    /// Inserts one event and answers its ID.
    fn event(&mut self, seq: SeqId, lane: LaneId, tick: i64, body: EventBody) -> EventId {
        let made = self.run(Command::Event(EventCmd::Insert {
            seq,
            lane,
            events: vec![EventSpec::new(Tick(tick), body)],
        }));
        match made[0] {
            AnyId::Event(e) => e,
            _ => panic!("no event"),
        }
    }

    fn region(&mut self, lane: LaneId, tick: i64, events: Vec<EventSpec>) -> EventId {
        self.run(Command::Region(RegionCmd::Insert {
            seq: MAIN,
            lane,
            tick: Tick(tick),
            length: Tick(4 * Q),
            name: None,
            events,
        }));
        let l = self.0.lane(MAIN, lane).unwrap();
        let at =
            |e: &&Event| e.tick == Tick(tick) && matches!(e.body, EventBody::MidiRegion { .. });
        l.active().unwrap().events.values().find(at).unwrap().id
    }

    /// Adds a take, puts one event in it with `fill`, and goes back.
    fn other_take(&mut self, lane: LaneId, fill: impl FnOnce(&mut Maker)) -> TakeId {
        let first = self.0.lane(MAIN, lane).unwrap().active_take;
        self.run(Command::Lane(LaneCmd::AddTake {
            seq: MAIN,
            lane,
            name: "Take 2".into(),
        }));
        let second = self.0.lane(MAIN, lane).unwrap().active_take;
        fill(self);
        self.run(Command::Lane(LaneCmd::SetActiveTake {
            seq: MAIN,
            lane,
            take: first,
        }));
        second
    }

    fn midi(&mut self, name: &str, dest: DestId, target: AutomationTarget, uses: SeqId) -> Midi {
        let lane = self.lane(name);
        self.run(Command::Lane(LaneCmd::SetDest {
            seq: MAIN,
            lane,
            dest: Some(dest),
        }));
        let first = self.region(
            lane,
            0,
            vec![
                note(0, 36),
                note(Q, 38),
                EventSpec::new(Tick(2 * Q), EventBody::Cc { index: 1, value: 9 }),
            ],
        );
        let second = self.region(lane, 4 * Q, vec![note(4 * Q, 36)]);
        let other_take = self.other_take(lane, |m| {
            m.event(MAIN, lane, 0, EventBody::note(36, 90, Tick(Q)));
        });
        let points = [(0, 0.2), (Q, 0.3), (2 * Q, 0.4)]
            .map(|(t, v)| self.event(MAIN, lane, t, EventBody::automation(target, v)));
        let reference = self.event(MAIN, lane, 16 * Q, EventBody::reference(uses));
        self.run(Command::Drum(DrumCmd::MarkDrumLane {
            seq: MAIN,
            lane,
            drum: true,
        }));
        let made = self.run(Command::Pattern(PatternCmd::Create {
            seq: MAIN,
            lane,
            tick: Tick(32 * Q),
            length: Tick(4 * Q),
            name: None,
        }));
        let AnyId::Event(pattern) = made[0] else {
            panic!("no pattern")
        };
        let p = self.0.event(pattern).unwrap().0.pattern().unwrap();
        let step_rows: Vec<StepRowId> = p.rows.iter().map(|r| r.id).collect();
        let on = Step {
            velocity: 30_000,
            repeats: 1,
        };
        self.run(Command::Pattern(PatternCmd::SetSteps {
            region: pattern,
            row: step_rows[0],
            steps: vec![(0, on)],
        }));
        let l = self.0.lane(MAIN, lane).unwrap();
        let rows = &l.drum.as_ref().unwrap().rows;
        let events: Vec<&Event> = l.active().unwrap().events.values().collect();
        let of = |f: fn(&EventBody) -> bool| -> Vec<EventId> {
            events.iter().filter(|e| f(&e.body)).map(|e| e.id).collect()
        };
        Midi {
            lane,
            other_take,
            rows: [rows[0].id, rows[1].id],
            regions: [first, second],
            pattern: (pattern, step_rows),
            notes: of(|b| matches!(b, EventBody::Note { .. })),
            cc: of(|b| matches!(b, EventBody::Cc { .. }))[0],
            points: points.to_vec(),
            reference,
            target,
        }
    }

    fn audio(&mut self, name: &str, out: OutputPathId, media: MediaId, synth: DestId) -> Audio {
        let lane = self.lane(name);
        self.run(Command::Lane(LaneCmd::SetOutput {
            seq: MAIN,
            lane,
            output: Some(out),
        }));
        self.run(Command::Lane(LaneCmd::SetInput {
            seq: MAIN,
            lane,
            input: Some(LaneInput::Audio {
                channels: InputChannels::Stereo(0),
                return_of: Some(synth),
            }),
        }));
        let place = |tick: i64| audio_insert(lane, tick, media);
        let region = |made: Vec<AnyId>| match made[0] {
            AnyId::Event(e) => e,
            _ => panic!("no region"),
        };
        let a = region(self.run(place(0)));
        let b = region(self.run(place(2 * Q)));
        self.run(Command::Audio(AudioCmd::Crossfade {
            event: b,
            length: CrossfadeLength::UpTo(44_100),
            shape: FadeShape::EqualPower,
        }));
        let other_take = self.other_take(lane, |m| {
            m.run(place(0));
        });
        Audio {
            lane,
            other_take,
            a,
            b,
            media,
        }
    }
}

fn note(tick: i64, pitch: u8) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(pitch, 30_000, Tick(Q / 2)))
}

/// Two seconds of `media`: four beats at the song's 120 BPM.
fn audio_insert(lane: LaneId, tick: i64, media: MediaId) -> Command {
    Command::Audio(AudioCmd::Insert {
        seq: MAIN,
        lane,
        tick: Tick(tick),
        media,
        source_offset: 0,
        length: 88_200,
        gain_db: 0.0,
        fade_in: Fade::default(),
        fade_out: Fade::default(),
    })
}

fn external(channel: u8) -> DestKind {
    DestKind::MidiEndpoint {
        endpoint_ref: "port".into(),
        group: 0,
        channel,
    }
}

fn plugin(id: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Builtin,
        id: id.into(),
        name: id.into(),
        vendor: String::new(),
        version: "1".into(),
    }
}

fn new_media(n: u32) -> NewMedia {
    NewMedia {
        path: format!("Media/loop{n}.caf"),
        sample_rate: 48_000,
        channels: 2,
        length_frames: 96_000,
        content_hash: format!("hash-{n}"),
        name: format!("Loop {n}"),
    }
}

fn layer(slot: PluginInstanceId, n: u32) -> Command {
    Command::Looper(LooperCmd::AddLayer {
        slot,
        seq: MAIN,
        loop_: 0,
        media: new_media(n),
        row: NewLoop {
            unit: LoopUnit::Beats,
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
    })
}

/// Bounce in Place of `regions` of `t`, or of all of it.
fn bounce(s: &Song, t: &Audio, regions: Option<&[EventId]>) -> Command {
    let out = s.doc.lane(MAIN, t.lane).unwrap().audio_out.unwrap();
    Command::Bounce(BounceCmd::InPlace {
        seq: MAIN,
        tracks: vec![BouncedTrack {
            part: Part {
                lane: t.lane,
                regions: regions.map(|r| r.iter().copied().collect()),
            },
            from: s.doc.mixer().find_kind(StripKind::AudioPath(out)).unwrap(),
            media: new_media(4),
            tick: Tick(0),
            source_offset: 0,
            length: 96_000,
        }],
    })
}

/// `doc` with its main sequence's tracks changed by `f`, as no command
/// changes them.
fn with_lanes(doc: &Document, f: impl Fn(&mut Lane)) -> Document {
    let mut r = DocumentRepr::from(doc.clone());
    r.sequences
        .iter_mut()
        .find(|s| s.id == MAIN)
        .unwrap()
        .lanes
        .iter_mut()
        .for_each(f);
    Document::from_parts(r).unwrap()
}

fn lock(seq: SeqId, lanes: Vec<LaneId>, locked: bool) -> Command {
    Command::Lane(LaneCmd::SetLocked { seq, lanes, locked })
}

/// The song: Lead, Bass (locked), Vox (locked), Keys, Gtr, Pad (locked).
fn song() -> Song {
    let mut m = Maker(Document::new());
    for name in ["Main", "Inner", "Riff", "Spare"] {
        m.run(Command::Sequence(SequenceCmd::New { name: name.into() }));
    }
    let dests = [
        m.dest("Synth", external(0)),
        m.dest("Other", external(1)),
        m.dest("Plug", DestKind::plugin("au:plug")),
        m.dest("Unused", external(3)),
    ];
    let outs = ["Out A", "Out B", "Out C"].map(|n| m.output(n));
    let media = [0, 1, 2, 3].map(|n| m.media(n));
    let buses = ["Bus A", "Bus B"].map(|n| m.bus(n));
    m.run(Command::Mixer(MixerCmd::AddSend {
        strip: buses[0],
        send: AuxSend::new(buses[1]),
    }));
    let insert = m.plugin(buses[0], plugin("eq"));
    let looper = m.plugin(buses[0], plugin("looper"));
    for n in [1, 2] {
        m.run(layer(looper, n));
    }
    let strip = |m: &Maker, o| m.0.mixer().find_kind(StripKind::AudioPath(o)).unwrap();
    let vox_strip = strip(&m, outs[0]);
    m.run(Command::Mixer(MixerCmd::SetEq {
        strip: vox_strip,
        plugin: Some(plugin("eq")),
    }));
    let c = Command::Groups(GroupCmd::NewGroup {
        name: "Group".into(),
        colour: Swatch::Red,
        members: vec![strip(&m, outs[0])],
    });
    let AnyId::Group(group) = m.run(c)[0] else {
        panic!("no group")
    };
    let c = Command::Groups(GroupCmd::NewVca {
        name: "VCA".into(),
        colour: Swatch::Red,
        members: vec![strip(&m, outs[0])],
    });
    let AnyId::Vca(vca) = m.run(c)[0] else {
        panic!("no VCA")
    };
    m.run(Command::Settings(SettingsCmd::SetLearn {
        map: learn(m.0.mixer().master(), 7),
    }));
    let lane_of = |m: &Maker, s: SeqId| m.0.sequence(s).unwrap().lanes[0].id;
    for s in [INNER, RIFF, SPARE] {
        let l = lane_of(&m, s);
        m.event(s, l, 0, EventBody::note(60, 100, Tick(Q)));
    }
    let inner_note =
        m.0.all_events()
            .find(|(l, e)| l.seq == INNER && matches!(e.body, EventBody::Note { .. }))
            .unwrap()
            .1
            .id;

    let lead = lane_of(&m, MAIN);
    m.run(Command::Lane(LaneCmd::Rename {
        seq: MAIN,
        lane: lead,
        name: "Lead".into(),
    }));
    m.run(Command::Lane(LaneCmd::SetDest {
        seq: MAIN,
        lane: lead,
        dest: Some(dests[0]),
    }));
    let lead_note = m.event(MAIN, lead, 0, EventBody::note(60, 100, Tick(Q)));
    let bass = m.midi(
        "Bass",
        dests[0],
        AutomationTarget::StripPan(buses[0]),
        INNER,
    );
    let vox = m.audio("Vox", outs[0], media[0], dests[0]);
    let keys = m.midi("Keys", dests[1], AutomationTarget::StripPan(buses[1]), RIFF);
    let gtr = m.audio("Gtr", outs[1], media[1], dests[1]);
    let pad = m.lane("Pad (Co-Producer)");
    m.event(MAIN, keys.lane, 24 * Q, EventBody::reference(INNER));
    m.run(lock(MAIN, vec![bass.lane, vox.lane, pad], true));
    let doc = with_lanes(&m.0, |l| {
        l.arm = l.id == pad;
        l.co_producer = [pad, vox.lane, keys.lane].contains(&l.id);
    });
    assert_eq!(validate(&doc), Vec::<String>::new());
    Song {
        doc,
        lead,
        lead_note,
        bass,
        keys,
        vox,
        gtr,
        pad,
        inner_note,
        dests,
        outs,
        media,
        buses,
        insert,
        looper,
        group,
        vca,
    }
}

fn learn(strip: StripId, cc: u8) -> LearnMap {
    LearnMap {
        source: LearnSource {
            port: "Knobs".into(),
            kind: LearnKind::Cc7 { channel: 0, cc },
        },
        target: AutomationTarget::StripFader(strip),
        mode: LearnMode::Absolute,
        pickup: true,
    }
}

// --------------------------------------------------------------- the cases

#[derive(Debug, Clone, Copy, PartialEq)]
enum Expect {
    /// Refused, naming this locked track.
    Refused(&'static str),
    Works,
}
use Expect::{Refused, Works};

struct Case {
    cmd: Command,
    expect: Expect,
    /// For the commands that act on the selection.
    selection: Selection,
}

fn select(lanes: &[LaneId], events: &[EventId]) -> Selection {
    Selection {
        time_range: Some((Tick(0), Tick(4 * Q))),
        lanes: lanes.iter().map(|l| (MAIN, *l)).collect(),
        events: events.iter().copied().collect(),
    }
}

fn write(target: AutomationTarget) -> AutomationWrite {
    AutomationWrite {
        seq: MAIN,
        target,
        start: Tick(0),
        end: Tick(Q),
        points: vec![(Tick(0), 0.5), (Tick(Q), 0.7)],
        shape: SegmentShape::Straight,
        end_shape: SegmentShape::Straight,
        lane_name: "Automation".into(),
    }
}

/// What any track refuses while it is locked.
fn track_cases(s: &Song, lane: LaneId, take: TakeId) -> Vec<Command> {
    let seq = MAIN;
    vec![
        Command::Lane(LaneCmd::Remove { seq, lane }),
        Command::Lane(LaneCmd::Rename {
            seq,
            lane,
            name: "New".into(),
        }),
        Command::Lane(LaneCmd::SetDest {
            seq,
            lane,
            dest: Some(s.dests[3]),
        }),
        Command::Lane(LaneCmd::SetOutput {
            seq,
            lane,
            output: Some(s.outs[2]),
        }),
        Command::Lane(LaneCmd::SetFlags {
            seq,
            lane,
            mute: None,
            solo: None,
            arm: Some(true),
        }),
        Command::Lane(LaneCmd::SetLength {
            seq,
            lane,
            length: Some(Tick(32 * Q)),
            looped: false,
            locked: false,
        }),
        Command::Lane(LaneCmd::SetPlayQuantize {
            seq,
            lane,
            quantize: Some(QuantizeSpec::grid(Tick(Q), 50)),
        }),
        Command::Lane(LaneCmd::SetPlayShift {
            seq,
            lane,
            shift: Tick(5),
        }),
        Command::Lane(LaneCmd::AddTake {
            seq,
            lane,
            name: "Take 3".into(),
        }),
        Command::Lane(LaneCmd::SetActiveTake { seq, lane, take }),
        Command::Lane(LaneCmd::RenameTake {
            seq,
            lane,
            take,
            name: "Best".into(),
        }),
        Command::Lane(LaneCmd::RemoveTake { seq, lane, take }),
        Command::Lane(LaneCmd::SetInput {
            seq,
            lane,
            input: Some(LaneInput::Midi {
                port: None,
                channel: Some(3),
            }),
        }),
        Command::Lane(LaneCmd::SetInputFx {
            seq,
            lane,
            chain: vec![InputFx {
                kind: InputFxKind::Transpose { semitones: 12 },
                bypass: false,
            }],
        }),
        Command::Lane(LaneCmd::SetMpe {
            seq,
            lane,
            mpe: Some(MpeConfig::default()),
        }),
        Command::Lane(LaneCmd::SetMonitor {
            seq,
            lane,
            monitor: MonitorMode::Input,
        }),
        Command::Lane(LaneCmd::SetFxActsOn {
            seq,
            lane,
            acts_on: FxActsOn::Playback,
        }),
    ]
}

/// What a MIDI track refuses while it is locked.
fn midi_cases(s: &Song, t: &Midi) -> Vec<(Command, Selection)> {
    let (seq, lane) = (MAIN, t.lane);
    let notes = t.notes.clone();
    let event = |c| Command::Event(c);
    let drum = |c| Command::Drum(c);
    let reference = |c| Command::Reference(c);
    let region = |c| Command::Region(c);
    let (beat, step_rows) = (t.pattern.0, &t.pattern.1);
    let pattern = |c| Command::Pattern(c);
    let mut out = track_cases(s, lane, t.other_take);
    out.extend([
        Command::Lane(LaneCmd::TrackSynth {
            seq,
            lane,
            channels: InputChannels::Mono(4),
            arm_midi: false,
        }),
        event(EventCmd::Insert {
            seq,
            lane,
            events: vec![note(Q, 40)],
        }),
        event(EventCmd::Delete {
            events: notes.clone(),
        }),
        event(EventCmd::Move {
            events: notes.clone(),
            delta: Tick(1),
            to_lane: None,
        }),
        event(EventCmd::Move {
            events: notes.clone(),
            delta: Tick(0),
            to_lane: Some((seq, s.lead)),
        }),
        event(EventCmd::Move {
            events: vec![s.lead_note],
            delta: Tick(0),
            to_lane: Some((seq, lane)),
        }),
        event(EventCmd::SetPitch {
            events: notes.clone(),
            pitch: 41,
        }),
        event(EventCmd::SetVelocity {
            events: notes.clone(),
            velocity: 7,
        }),
        event(EventCmd::SetDuration {
            events: notes.clone(),
            duration: Tick(9),
        }),
        event(EventCmd::SetValue {
            events: vec![t.cc],
            value: 77,
        }),
        event(EventCmd::SetDest {
            events: notes.clone(),
            dest: Some(s.dests[3]),
        }),
        event(EventCmd::SetGroupChannel {
            events: notes.clone(),
            group_channel: Some((0, 5)),
        }),
        event(EventCmd::SetMute {
            events: notes.clone(),
            mute: true,
        }),
        event(EventCmd::Nudge {
            events: notes.clone(),
            ticks: Tick(1),
            semitones: 1,
        }),
        event(EventCmd::Duplicate {
            events: notes.clone(),
            ticks: Tick(Q),
            semitones: 0,
        }),
        event(EventCmd::Resize {
            events: notes.clone(),
            delta: Tick(3),
        }),
        event(EventCmd::TransposeInScale {
            events: notes.clone(),
            steps: 1,
            root: 0,
            mask: 0b1010_1011_0101,
        }),
        event(EventCmd::SetPerNote {
            events: notes.clone(),
            kind: PerNoteKind::PitchBend,
            from: Tick(0),
            to: Tick(Q),
            points: vec![(Tick(1), 5)],
        }),
        event(EventCmd::SetShape {
            events: t.points.clone(),
            shape: SegmentShape::Hold,
        }),
        event(EventCmd::ThinAutomation {
            events: t.points.clone(),
            thinning: Thinning::High,
            stepped: BTreeSet::new(),
        }),
        event(EventCmd::Replace {
            event: notes[0],
            spec: note(3, 50),
        }),
        event(EventCmd::Paste {
            seq,
            tracks: vec![PasteTrack {
                lane,
                events: vec![PasteEvent {
                    key: 0,
                    owner: None,
                    spec: note(Q, 40),
                }],
            }],
        }),
        drum(DrumCmd::MarkDrumLane {
            seq,
            lane,
            drum: false,
        }),
        drum(DrumCmd::AddRow {
            seq,
            lane,
            name: "Clap".into(),
            note: 39,
            dest: None,
        }),
        drum(DrumCmd::RenameRow {
            seq,
            lane,
            row: t.rows[0],
            name: "Kick".into(),
        }),
        drum(DrumCmd::SetRowNote {
            seq,
            lane,
            row: t.rows[0],
            note: 35,
            name: None,
        }),
        drum(DrumCmd::SetRowShowVelocity {
            seq,
            lane,
            row: t.rows[0],
            show: true,
        }),
        drum(DrumCmd::ReorderRow {
            seq,
            lane,
            row: t.rows[0],
            to: 1,
        }),
        drum(DrumCmd::RemoveRow {
            seq,
            lane,
            row: t.rows[0],
        }),
        drum(DrumCmd::MoveRowToLane {
            seq,
            lane,
            row: t.rows[0],
            to_lane: s.lead,
        }),
        drum(DrumCmd::SplitRowToLane {
            seq,
            lane,
            row: t.rows[0],
        }),
        drum(DrumCmd::Paint {
            seq,
            lane,
            row: t.rows[0],
            hits: vec![DrumHit {
                tick: Tick(3 * Q),
                velocity: 9_000,
            }],
            window: Tick(Q / 4),
            duration: Tick(Q / 4),
        }),
        reference(ReferenceCmd::Insert {
            seq,
            lane,
            tick: Tick(20 * Q),
            target: SPARE,
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 0,
        }),
        reference(ReferenceCmd::FromRange {
            seq,
            lanes: vec![lane],
            range: (Tick(0), Tick(4 * Q)),
            per_lane: false,
            round_to_bars: false,
            loop_count: LoopCount::Count(1),
        }),
        reference(ReferenceCmd::RePoint {
            event: t.reference,
            target: SPARE,
        }),
        reference(ReferenceCmd::MakePrivateCopy { event: t.reference }),
        reference(ReferenceCmd::Flatten { event: t.reference }),
        reference(ReferenceCmd::SetParams {
            event: t.reference,
            length: None,
            loop_count: LoopCount::Count(2),
            transpose: 0,
        }),
        region(RegionCmd::Move {
            regions: t.regions.to_vec(),
            delta: Tick(Q),
            to_lane: None,
        }),
        region(RegionCmd::Copy {
            regions: vec![t.regions[0]],
            delta: Tick(8 * Q),
            to_lane: None,
        }),
        region(RegionCmd::Trim {
            region: t.regions[0],
            start: Tick(0),
            length: Tick(3 * Q),
        }),
        region(RegionCmd::Split {
            regions: vec![t.regions[0]],
            at: Tick(2 * Q),
        }),
        region(RegionCmd::SplitEvery {
            region: t.regions[0],
            every: Tick(Q),
        }),
        region(RegionCmd::Insert {
            seq,
            lane,
            tick: Tick(12 * Q),
            length: Tick(Q),
            name: None,
            events: vec![],
        }),
        region(RegionCmd::SetName {
            region: t.regions[0],
            name: Some("Verse".into()),
        }),
        region(RegionCmd::SetLoop {
            regions: vec![t.regions[1]],
            loop_count: LoopCount::Count(2),
        }),
        region(RegionCmd::Join {
            regions: t.regions.to_vec(),
        }),
        pattern(PatternCmd::Create {
            seq,
            lane,
            tick: Tick(40 * Q),
            length: Tick(4 * Q),
            name: None,
        }),
        pattern(PatternCmd::SetSteps {
            region: beat,
            row: step_rows[0],
            steps: vec![(
                4,
                Step {
                    velocity: 30_000,
                    repeats: 2,
                },
            )],
        }),
        pattern(PatternCmd::SetRow {
            region: beat,
            row: step_rows[0],
            change: RowChange {
                mute: Some(true),
                ..RowChange::default()
            },
        }),
        pattern(PatternCmd::AddRow {
            region: beat,
            note: 75,
            name: "Claves".into(),
        }),
        pattern(PatternCmd::RemoveRow {
            region: beat,
            row: step_rows[1],
        }),
        pattern(PatternCmd::MoveRow {
            region: beat,
            row: step_rows[0],
            to: 1,
        }),
        pattern(PatternCmd::Spread {
            region: beat,
            row: step_rows[0],
            hits: 5,
        }),
        pattern(PatternCmd::Turn {
            region: beat,
            row: step_rows[0],
            by: 1,
        }),
        pattern(PatternCmd::SetSwing {
            region: beat,
            swing: 66,
        }),
        pattern(PatternCmd::ToNotes {
            regions: vec![beat],
        }),
        pattern(PatternCmd::FromNotes {
            region: t.regions[1],
        }),
        // A pattern is a region: what edits one reaches it too.
        region(RegionCmd::Move {
            regions: vec![beat],
            delta: Tick(Q),
            to_lane: None,
        }),
        region(RegionCmd::Move {
            regions: vec![beat],
            delta: Tick(0),
            to_lane: Some((seq, s.lead)),
        }),
        region(RegionCmd::Split {
            regions: vec![beat],
            at: Tick(33 * Q),
        }),
        region(RegionCmd::SetLoop {
            regions: vec![beat],
            loop_count: LoopCount::Count(2),
        }),
        event(EventCmd::SetMute {
            events: vec![beat],
            mute: true,
        }),
        event(EventCmd::Delete { events: vec![beat] }),
        Command::Record(RecordPass {
            lanes: vec![LaneRecord {
                seq,
                lane,
                clear: vec![],
                active: RecordedContent {
                    events: vec![note(Q, 40)],
                    ..RecordedContent::default()
                },
                takes: vec![],
            }],
            ..RecordPass::default()
        }),
        Command::Record(RecordPass {
            automation: vec![write(t.target)],
            ..RecordPass::default()
        }),
        Command::WriteAutomation(write(t.target)),
        Command::ModifyNotes {
            seq,
            lanes: vec![lane],
            range: None,
            modify: Modify::Move { delta: Tick(1) },
        },
    ]);
    let mut out: Vec<(Command, Selection)> =
        out.into_iter().map(|c| (c, Selection::default())).collect();
    let chosen = select(&[lane], &notes);
    out.push((
        reference(ReferenceCmd::FromSelection {
            seq,
            per_lane: true,
            round_to_bars: false,
            loop_count: LoopCount::Count(1),
        }),
        chosen.clone(),
    ));
    for to_copy in [false, true] {
        let c = Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(Modify::Move { delta: Tick(1) }),
            to_copy,
        };
        out.push((c, chosen.clone()));
    }
    out
}

/// What an audio track refuses while it is locked.
fn audio_cases(s: &Song, t: &Audio) -> Vec<Command> {
    let (seq, lane) = (MAIN, t.lane);
    let fade = Fade {
        length_frames: 100,
        shape: FadeShape::Linear,
    };
    let mut out = track_cases(s, lane, t.other_take);
    out.push(bounce(s, t, Some(&[t.a])));
    out.push(audio_insert(lane, 12 * Q, t.media));
    out.push(Command::Media(MediaCmd::Remove {
        media: t.media,
        replacement: Some(s.media[2]),
    }));
    out.extend(
        [
            AudioCmd::Trim {
                event: t.a,
                front_frames: 0,
                back_frames: 10,
            },
            AudioCmd::Split {
                event: t.a,
                at: Tick(Q),
            },
            AudioCmd::SetName {
                event: t.a,
                name: Some("Take".into()),
            },
            AudioCmd::SetGain {
                event: t.a,
                gain_db: -3.0,
            },
            AudioCmd::SetFades {
                event: t.a,
                fade_in: fade,
                fade_out: fade,
            },
            AudioCmd::Normalize {
                regions: vec![(t.a, 0.5)],
                peak_db: -1.0,
            },
            AudioCmd::FadeTo {
                events: vec![t.a],
                at: Tick(Q),
                edge: FadeEdge::In,
            },
            AudioCmd::RemoveFades { events: vec![t.b] },
            AudioCmd::SetSource {
                event: t.a,
                media: s.media[2],
                source_offset: 10,
                length: 88_200,
            },
            AudioCmd::Crossfade {
                event: t.b,
                length: CrossfadeLength::Frames(500),
                shape: FadeShape::Linear,
            },
            AudioCmd::RemoveCrossfade { event: t.b },
        ]
        .map(Command::Audio),
    );
    out.push(Command::Region(RegionCmd::Move {
        regions: vec![t.a, t.b],
        delta: Tick(Q),
        to_lane: None,
    }));
    out.push(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane,
        mute: Some(true),
        solo: None,
        arm: Some(true),
    }));
    out
}

/// Every command that a lock never stops, whatever it is used on.
fn free_cases(s: &Song) -> Vec<Command> {
    let seq = MAIN;
    let bass = s.bass.lane;
    let bus = s.buses[0];
    let master = s.doc.mixer().master();
    let strip = |o| s.doc.mixer().find_kind(StripKind::AudioPath(o)).unwrap();
    let (vox_strip, gtr_strip) = (strip(s.outs[0]), strip(s.outs[1]));
    let swap = |media: MediaId, rate: u32| MediaSwap {
        media,
        path: format!("Media/new{}.caf", media.0),
        length_frames: 441_000 * u64::from(rate) / 44_100,
        content_hash: None,
    };
    let mut out: Vec<Command> = vec![];
    out.extend(
        [
            SequenceCmd::New { name: "X".into() },
            SequenceCmd::Duplicate { seq },
            SequenceCmd::Rename {
                seq,
                name: "Y".into(),
            },
            SequenceCmd::Delete {
                seq: SPARE,
                delete_references: false,
            },
            SequenceCmd::Delete {
                seq: RIFF,
                delete_references: true,
            },
            SequenceCmd::SetKind {
                seq,
                kind: SeqKind::Generated {
                    generator: GeneratorParams {
                        generator: "g".into(),
                        params: Default::default(),
                    },
                },
            },
            SequenceCmd::SetKeyboardSlot {
                seq,
                slot: Some(KeySlot {
                    key: "a".into(),
                    modifiers: 0,
                }),
            },
            SequenceCmd::SetTempo {
                seq,
                tempo: TempoMap::constant(Bpm::whole(140)).unwrap(),
            },
            SequenceCmd::SetMeter {
                seq,
                meter: three_four(),
            },
            SequenceCmd::SetMarkers {
                seq,
                markers: im::Vector::unit(Marker {
                    tick: Tick(0),
                    name: "Intro".into(),
                }),
            },
            SequenceCmd::SetStartOffset {
                seq,
                offset: Tick(Q),
            },
            SequenceCmd::SetLength {
                seq,
                length: SeqLength::Locked(Tick(64 * Q)),
            },
            SequenceCmd::SetComment {
                seq,
                comment: "c".into(),
            },
            SequenceCmd::SetLoopRange {
                seq,
                range: Some(LoopRange {
                    start: Tick(0),
                    end: Tick(4 * Q),
                }),
            },
        ]
        .map(Command::Sequence),
    );
    out.extend(
        [
            LaneCmd::Add {
                seq,
                name: "New".into(),
                index: Some(0),
            },
            LaneCmd::Reorder {
                seq,
                lane: bass,
                to: 4,
            },
            LaneCmd::Duplicate { seq, lane: bass },
            LaneCmd::SetFlags {
                seq,
                lane: bass,
                mute: Some(true),
                solo: Some(true),
                arm: None,
            },
            LaneCmd::SetFlags {
                seq,
                lane: s.pad,
                mute: None,
                solo: None,
                arm: Some(false),
            },
            LaneCmd::SetHidden {
                seq,
                lanes: vec![bass, s.pad, s.keys.lane],
                hidden: true,
            },
            LaneCmd::SetLocked {
                seq,
                lanes: vec![bass],
                locked: false,
            },
            LaneCmd::SetLocked {
                seq,
                lanes: vec![s.pad, s.keys.lane],
                locked: true,
            },
            // Neither has the mark in its name, so only the mark goes.
            LaneCmd::MakeMine {
                seq,
                lane: s.vox.lane,
            },
            LaneCmd::MakeMine {
                seq,
                lane: s.keys.lane,
            },
        ]
        .map(Command::Lane),
    );
    // Inside a sequence a locked track uses, and copying from the track.
    out.push(Command::Event(EventCmd::SetPitch {
        events: vec![s.inner_note],
        pitch: 61,
    }));
    out.push(Command::Region(RegionCmd::Copy {
        regions: vec![s.bass.regions[0]],
        delta: Tick(0),
        to_lane: Some((seq, s.lead)),
    }));
    out.extend(
        [
            RoutingCmd::AddDestination {
                name: "D".into(),
                kind: external(9),
                default_patch: None,
            },
            RoutingCmd::RenameDestination {
                dest: s.dests[0],
                name: "D".into(),
            },
            RoutingCmd::EditDestination {
                dest: s.dests[0],
                kind: external(8),
                default_patch: None,
            },
            RoutingCmd::RemoveDestination {
                dest: s.dests[1],
                replacement: Some(s.dests[3]),
            },
            RoutingCmd::AddOutput {
                name: "O".into(),
                reference: "o".into(),
            },
            RoutingCmd::RenameOutput {
                output: s.outs[0],
                name: "O".into(),
            },
            RoutingCmd::EditOutput {
                output: s.outs[0],
                reference: "o".into(),
            },
            RoutingCmd::RemoveOutput {
                output: s.outs[1],
                replacement: Some(s.outs[2]),
            },
            RoutingCmd::SetMpe {
                dest: s.dests[0],
                mpe: Some(MpeConfig::default()),
            },
            RoutingCmd::SetReturnLatency {
                dest: s.dests[0],
                ms: 5.0,
            },
            RoutingCmd::SetMidiMix {
                dest: s.dests[0],
                mix: MidiMix {
                    volume: Some(90),
                    ..MidiMix::default()
                },
            },
        ]
        .map(Command::Routing),
    );
    out.extend(
        [
            MediaCmd::Add {
                path: "Media/x.caf".into(),
                sample_rate: 48_000,
                channels: 1,
                length_frames: 10,
                content_hash: None,
                name: None,
                origin: Some(MediaOrigin::Bounced),
            },
            MediaCmd::Rename {
                media: s.vox.media,
                name: "M".into(),
            },
            MediaCmd::Compact,
            // These two rescale Vox's regions.
            MediaCmd::Relink {
                media: s.vox.media,
                path: "Media/y.caf".into(),
                content_hash: None,
                length_frames: 882_000,
                channels: 2,
                sample_rate: 88_200,
            },
            MediaCmd::Convert {
                swaps: vec![swap(s.vox.media, 48_000)],
            },
        ]
        .map(Command::Media),
    );
    out.extend(
        [
            SettingsCmd::SetTemplate {
                name: "T".into(),
                template: Some(core_model::modify::ModifyTemplate {
                    rule: None,
                    mode: SelectMode::Select,
                    modify: None,
                    to_copy: false,
                }),
            },
            SettingsCmd::SetHistoryDepth { depth: 50 },
            SettingsCmd::SetAutosaveKeep { keep: 3 },
            SettingsCmd::SetFormat {
                format: AudioFormat {
                    sample_rate: 96_000,
                    ..AudioFormat::DEFAULT
                },
                swaps: s.media.iter().map(|m| swap(*m, 96_000)).collect(),
            },
            SettingsCmd::SetLearn {
                map: learn(master, 8),
            },
            SettingsCmd::RemoveLearn {
                source: None,
                target: Some(AutomationTarget::StripFader(master)),
            },
            SettingsCmd::SetInfo {
                info: SongInfo {
                    title: Some("T".into()),
                    ..SongInfo::default()
                },
            },
            SettingsCmd::SetClick {
                click: ClickSettings {
                    on: true,
                    ..ClickSettings::default()
                },
            },
        ]
        .map(Command::Settings),
    );
    out.extend(
        [
            MixerCmd::AddBus {
                name: "B".into(),
                index: None,
            },
            MixerCmd::RemoveBus { strip: bus },
            MixerCmd::RenameStrip {
                strip: vox_strip,
                name: "B".into(),
            },
            MixerCmd::MoveStrip {
                strip: vox_strip,
                index: 3,
            },
            MixerCmd::SetGain {
                strip: vox_strip,
                gain_db: -6.0,
            },
            MixerCmd::SetPan {
                strip: vox_strip,
                pan: 0.5,
            },
            MixerCmd::SetMute {
                strip: vox_strip,
                mute: true,
            },
            MixerCmd::SetSolo {
                strip: vox_strip,
                solo: true,
            },
            MixerCmd::SetOutput {
                strip: vox_strip,
                output: Output::Bus(bus),
            },
            MixerCmd::AddSend {
                strip: vox_strip,
                send: AuxSend::new(bus),
            },
            MixerCmd::EditSend {
                strip: bus,
                index: 0,
                send: AuxSend {
                    level_db: -9.0,
                    ..AuxSend::new(s.buses[1])
                },
            },
            MixerCmd::RemoveSend {
                strip: bus,
                index: 0,
            },
            MixerCmd::AddInsert {
                strip: vox_strip,
                index: None,
                plugin: plugin("eq"),
            },
            MixerCmd::RemoveInsert { slot: s.insert },
            MixerCmd::MoveInsert {
                slot: s.insert,
                strip: vox_strip,
                index: 0,
            },
            MixerCmd::InsertToEq { slot: s.insert },
            MixerCmd::EqToInsert {
                strip: vox_strip,
                index: 0,
            },
            MixerCmd::SetBypass {
                slot: s.insert,
                bypass: true,
            },
            MixerCmd::SetSidechain {
                slot: s.insert,
                source: Some(vox_strip),
            },
            MixerCmd::SetPluginParams {
                slot: s.insert,
                params: vec![(ParamId(1), 0.5)],
            },
            MixerCmd::AddInstrumentOutput {
                dest: s.dests[2],
                index: 1,
                name: "Out 2".into(),
            },
            MixerCmd::SetAutomationMode {
                strips: vec![vox_strip],
                mode: AutomationMode::Touch,
            },
            MixerCmd::SetEq {
                strip: vox_strip,
                plugin: Some(plugin("eq")),
            },
            MixerCmd::SetPluginState {
                slot: s.insert,
                bytes: vec![1, 2, 3].into(),
            },
            MixerCmd::SetColour {
                strip: vox_strip,
                colour: Some(Swatch::Green),
            },
            MixerCmd::MakeMine { strip: vox_strip },
        ]
        .map(Command::Mixer),
    );
    let slot = s.looper;
    out.push(layer(slot, 3));
    out.extend(
        [
            LooperCmd::ShowLayers {
                slot,
                loop_: 0,
                shown: 1,
            },
            LooperCmd::Clear {
                slot,
                loops: [true, false],
            },
            LooperCmd::Set {
                slot,
                loop_: 0,
                change: LoopChange::Level(-6.0),
            },
            LooperCmd::Set {
                slot,
                loop_: 0,
                change: LoopChange::Output(Some(Output::Master)),
            },
            LooperCmd::SetOptions {
                slot,
                take_turns: true,
                stop_at: LoopStopAt::Fade,
                with_song: true,
            },
            LooperCmd::ToTrack {
                slot,
                loop_: 0,
                seq: MAIN,
                tracks: vec![LoopTrack {
                    name: "Loop 1".into(),
                    media: new_media(3),
                    copies: vec![LoopCopy {
                        tick: Tick(0),
                        source_offset: 0,
                        length: 96_000,
                    }],
                }],
            },
        ]
        .map(Command::Looper),
    );
    // Whole tracks: muting a locked one is free.
    out.extend([&s.vox, &s.gtr].map(|t| bounce(s, t, None)));
    let (group, vca) = (s.group, s.vca);
    out.extend(
        [
            GroupCmd::NewGroup {
                name: "G".into(),
                colour: Swatch::Green,
                members: vec![gtr_strip],
            },
            GroupCmd::RenameGroup {
                group,
                name: "G".into(),
            },
            GroupCmd::SetGroupColour {
                group,
                colour: Swatch::Green,
            },
            GroupCmd::AddToGroup {
                group,
                strips: vec![gtr_strip],
            },
            GroupCmd::RemoveFromGroup {
                group,
                strips: vec![vox_strip],
            },
            GroupCmd::SetGroupLinks {
                group,
                mute: Some(false),
                solo: None,
            },
            GroupCmd::DeleteGroup { group },
            GroupCmd::NewVca {
                name: "V".into(),
                colour: Swatch::Green,
                members: vec![vox_strip],
            },
            GroupCmd::RenameVca {
                vca,
                name: "V".into(),
            },
            GroupCmd::SetVcaColour {
                vca,
                colour: Swatch::Green,
            },
            GroupCmd::AssignVca {
                vca,
                strips: vec![gtr_strip],
            },
            GroupCmd::UnassignVca {
                vca,
                strips: vec![vox_strip],
            },
            GroupCmd::SetVcaLevel { vca, gain_db: -3.0 },
            GroupCmd::SetVcaMute { vca, mute: true },
            GroupCmd::SetVcaSolo { vca, solo: true },
            GroupCmd::SetVcaMode {
                vca,
                mode: AutomationMode::Touch,
            },
            GroupCmd::DeleteVca { vca },
        ]
        .map(Command::Groups),
    );
    out
}

fn three_four() -> MeterMap {
    let mut e = *MeterMap::default().entries().front().unwrap();
    e.meter = Meter { num: 3, ..e.meter };
    MeterMap::new(vec![MeterEntry { ..e }]).unwrap()
}

/// Every row of "What a locked track refuses". The same command is
/// refused on a locked track and works on an unlocked one like it.
fn cases(s: &Song) -> Vec<Case> {
    let mut out: Vec<Case> = vec![];
    for (track, expect) in [(&s.bass, Refused("Bass")), (&s.keys, Works)] {
        out.extend(
            midi_cases(s, track)
                .into_iter()
                .map(|(cmd, selection)| Case {
                    cmd,
                    expect,
                    selection,
                }),
        );
    }
    let mut plain = |expect: Expect, cmds: Vec<Command>| {
        out.extend(cmds.into_iter().map(|cmd| Case {
            cmd,
            expect,
            selection: Selection::default(),
        }));
    };
    plain(Refused("Vox"), audio_cases(s, &s.vox));
    plain(Works, audio_cases(s, &s.gtr));
    plain(Works, free_cases(s));
    plain(
        Refused("Bass"),
        vec![
            Command::Sequence(SequenceCmd::Delete {
                seq: MAIN,
                delete_references: false,
            }),
            Command::Sequence(SequenceCmd::Delete {
                seq: INNER,
                delete_references: true,
            }),
            Command::Drum(DrumCmd::MoveRowToLane {
                seq: MAIN,
                lane: s.keys.lane,
                row: s.keys.rows[0],
                to_lane: s.bass.lane,
            }),
            Command::Region(RegionCmd::Copy {
                regions: vec![s.keys.regions[0]],
                delta: Tick(0),
                to_lane: Some((MAIN, s.bass.lane)),
            }),
            Command::Routing(RoutingCmd::RemoveDestination {
                dest: s.dests[0],
                replacement: Some(s.dests[3]),
            }),
        ],
    );
    plain(
        Refused("Vox"),
        vec![
            // Lead is free, but Vox records its synth's return.
            Command::Lane(LaneCmd::TrackSynth {
                seq: MAIN,
                lane: s.lead,
                channels: InputChannels::Mono(4),
                arm_midi: true,
            }),
            // Vox stops recording the return of what is no synth now.
            Command::Routing(RoutingCmd::EditDestination {
                dest: s.dests[0],
                kind: DestKind::plugin("au:new"),
                default_patch: None,
            }),
            Command::Routing(RoutingCmd::RemoveOutput {
                output: s.outs[0],
                replacement: Some(s.outs[2]),
            }),
            // Only Vox plays this channel.
            Command::WriteAutomation(write(AutomationTarget::StripFader(
                s.doc
                    .mixer()
                    .find_kind(StripKind::AudioPath(s.outs[0]))
                    .unwrap(),
            ))),
        ],
    );
    plain(
        Refused("Pad (Co-Producer)"),
        vec![Command::Lane(LaneCmd::MakeMine {
            seq: MAIN,
            lane: s.pad,
        })],
    );
    for modify_selects in [&s.bass, &s.keys] {
        out.push(Case {
            cmd: Command::SelectAndModify {
                rule: Some(Rule::PitchRange { low: 0, high: 127 }),
                mode: SelectMode::Select,
                modify: None,
                to_copy: false,
            },
            expect: Works,
            selection: select(&[modify_selects.lane], &[]),
        });
    }
    out
}

fn run(doc: &Document, case: &Case) -> core_model::Result<Document> {
    let ctx = Context {
        selection: &case.selection,
        filter: &ViewFilter::default(),
    };
    apply_in(doc, ctx, &case.cmd).map(|a| a.doc)
}

/// Every locked track, less what a lock leaves free. With `rescaled`,
/// less the frame numbers of its regions too.
fn locked_tracks(doc: &Document, of: &Document, rescaled: bool) -> Vec<Lane> {
    let locked = |s: SeqId, l: LaneId| of.lane(s, l).is_ok_and(|l| l.locked);
    let mut out = vec![];
    for s in doc.sequences().values() {
        for l in s.lanes.iter().filter(|l| locked(s.id, l.id)) {
            let mut l = l.clone();
            (l.mute, l.solo, l.arm) = (false, false, false);
            (l.hidden, l.locked, l.co_producer) = (false, false, false);
            for t in l.takes.iter_mut().filter(|_| rescaled) {
                let events: Vec<Event> = t.events.values().cloned().collect();
                for mut e in events {
                    if let EventBody::AudioRegion {
                        source_offset,
                        length,
                        fade_in,
                        fade_out,
                        ..
                    } = &mut e.body
                    {
                        (*source_offset, *length) = (0, 0);
                        (fade_in.length_frames, fade_out.length_frames) = (0, 0);
                    }
                    t.events.insert(e.key(), e);
                }
            }
            out.push(l);
        }
    }
    out.sort_by_key(|l| l.id);
    out
}

/// The armed tracks among those locked in `of`. A lock lets one leave the
/// list, not join it.
fn locked_and_armed(doc: &Document, of: &Document) -> BTreeSet<LaneId> {
    let locked = |s: SeqId, l: LaneId| of.lane(s, l).is_ok_and(|l| l.locked);
    doc.sequences()
        .values()
        .flat_map(|s| s.lanes.iter().map(move |l| (s.id, l)))
        .filter(|(s, l)| l.arm && locked(*s, l.id))
        .map(|(_, l)| l.id)
        .collect()
}

/// `doc` with every track of the main sequence unlocked.
fn unlocked(doc: &Document) -> Document {
    let lanes = doc.sequence(MAIN).unwrap().lanes.iter().map(|l| l.id);
    apply(doc, &lock(MAIN, lanes.collect(), false)).unwrap().doc
}

#[test]
fn every_command_on_a_locked_track() {
    let s = song();
    let open = unlocked(&s.doc);
    let mut wrong: Vec<String> = vec![];
    for case in cases(&s) {
        let c = &case.cmd;
        let mut fail = |what: String| wrong.push(format!("{c:?}\n    {what}"));
        let got = run(&s.doc, &case);
        match case.expect {
            Refused(name) => {
                let want = ModelError::TrackLocked { name: name.into() };
                match got {
                    Err(e) if e == want => assert_eq!(
                        e.to_string(),
                        format!("{name} is locked. Nothing was changed.")
                    ),
                    Err(e) => fail(format!("refused with {e:?}, not {want:?}")),
                    Ok(_) => fail(format!("works, not {want:?}")),
                }
                match run(&open, &case) {
                    Ok(d) if d == open => fail("changes nothing on an unlocked track".into()),
                    Ok(_) => {}
                    Err(e) => fail(format!("refused on an unlocked track: {e}")),
                }
            }
            Works => match got {
                Err(e) => fail(format!("refused: {e}")),
                Ok(d) => {
                    let rescaled = rule(c) == LockRule::Rescales;
                    if locked_tracks(&s.doc, &s.doc, rescaled)
                        != locked_tracks(&d, &s.doc, rescaled)
                    {
                        fail("changed a locked track".into());
                    }
                    if !locked_and_armed(&d, &s.doc).is_subset(&locked_and_armed(&s.doc, &s.doc)) {
                        fail("armed a locked track".into());
                    }
                    // Else the case shows nothing. These two may leave
                    // the song as it was.
                    let idle = matches!(
                        c,
                        Command::SelectAndModify { modify: None, .. }
                            | Command::Mixer(MixerCmd::MakeMine { .. })
                    );
                    if !idle && d == s.doc {
                        fail("changes nothing".into());
                    }
                }
            },
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The rule says "checked" for a command that some case refuses, and for
/// no other.
#[test]
fn the_rule_agrees_with_the_cases() {
    let s = song();
    let payloads = payloads(&command_sources());
    let mut refused: BTreeMap<String, bool> = BTreeMap::new();
    for c in cases(&s) {
        let is = c.expect != Works;
        *refused.entry(variant(&c.cmd, &payloads)).or_default() |= is;
        if is {
            assert_eq!(rule(&c.cmd), LockRule::Checked, "{:?}", c.cmd);
        }
    }
    for c in cases(&s) {
        if !refused[&variant(&c.cmd, &payloads)] {
            assert_ne!(rule(&c.cmd), LockRule::Checked, "{:?}", c.cmd);
        }
    }
    let rescales = cases(&s)
        .iter()
        .filter(|c| rule(&c.cmd) == LockRule::Rescales)
        .map(|c| variant(&c.cmd, &payloads))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        rescales.into_iter().collect::<Vec<_>>(),
        [
            "MediaCmd::Convert",
            "MediaCmd::Relink",
            "SettingsCmd::SetFormat"
        ]
    );
}

// ---------------------------------------------------------------- the scan

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// Every source file under `dir`: its path below `src`, with `/`, and its
/// text.
fn sources(dir: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            let below = path.strip_prefix(src()).unwrap();
            let parts: Vec<_> = below.iter().map(|p| p.to_str().unwrap()).collect();
            out.push((parts.join("/"), std::fs::read_to_string(&path).unwrap()));
        }
    }
    out.sort();
    out
}

fn command_sources() -> String {
    let all = sources(&src().join("command"));
    assert!(all.len() > 10, "the command files are in src/command");
    all.into_iter().map(|(_, text)| text + "\n").collect()
}

/// `text` without its `//` comments.
fn uncommented(text: &str) -> String {
    text.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The variants of `Command` and of every `pub enum …Cmd` in `text`: the
/// enum, the variant, and what the variant holds in parentheses.
fn variants(text: &str) -> Vec<(String, String, String)> {
    let text = uncommented(text);
    let mut out = vec![];
    for after in text.split("pub enum ").skip(1) {
        let (name, body) = after.split_once('{').unwrap();
        let name = name.trim();
        if name != "Command" && !name.ends_with("Cmd") {
            continue;
        }
        let mut depth = 0;
        let mut item = String::new();
        let mut items = vec![];
        for c in body.chars() {
            match c {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => depth -= 1,
                _ => {}
            }
            if depth < 0 {
                break;
            }
            if c == ',' && depth == 0 {
                items.push(std::mem::take(&mut item));
            } else {
                item.push(c);
            }
        }
        items.push(item);
        for item in items {
            // An attribute before the variant.
            let mut item = item.trim();
            while item.starts_with("#[") {
                item = item.split_once(']').unwrap().1.trim();
            }
            let end = item.find(|c: char| !c.is_alphanumeric() && c != '_');
            let (variant, rest) = item.split_at(end.unwrap_or(item.len()));
            if variant.is_empty() {
                continue;
            }
            let holds = rest.trim().strip_prefix('(').unwrap_or("");
            let holds = holds.trim_end_matches(')').trim();
            out.push((name.into(), variant.into(), holds.into()));
        }
    }
    out
}

/// What each variant of `Command` holds, when that is an enum of commands.
fn payloads(text: &str) -> BTreeMap<String, String> {
    variants(text)
        .into_iter()
        .filter(|(e, _, holds)| e == "Command" && holds.ends_with("Cmd"))
        .map(|(_, v, holds)| (v, holds))
        .collect()
}

/// A command's variant as the scan names it ("LaneCmd::SetFlags").
fn variant(c: &Command, payloads: &BTreeMap<String, String>) -> String {
    let debug = format!("{c:?}");
    let mut words = debug
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty());
    let outer = words.next().unwrap();
    match payloads.get(outer) {
        Some(inner) => format!("{inner}::{}", words.next().unwrap()),
        None => format!("Command::{outer}"),
    }
}

/// One line for each variant in `text` that `cased` lacks.
fn undecided(text: &str, cased: &BTreeSet<String>) -> Vec<String> {
    let payloads = payloads(text);
    variants(text)
        .into_iter()
        .filter(|(e, v, _)| e != "Command" || !payloads.contains_key(v))
        .map(|(e, v, _)| format!("{e}::{v}"))
        .filter(|v| !cased.contains(v))
        .map(|v| {
            format!("`{v}` has no case in tests/lock.rs. Decide whether a locked track refuses it.")
        })
        .collect()
}

#[test]
fn every_command_variant_has_a_case() {
    let text = command_sources();
    let payloads = payloads(&text);
    let cased: BTreeSet<String> = cases(&song())
        .iter()
        .map(|c| variant(&c.cmd, &payloads))
        .collect();
    // The scan reads what is there: each case is a variant it found.
    let found: BTreeSet<String> = variants(&text)
        .into_iter()
        .map(|(e, v, _)| format!("{e}::{v}"))
        .collect();
    assert_eq!(cased.difference(&found).collect::<Vec<_>>(), [""; 0]);
    assert_eq!(payloads.len(), 15, "{payloads:?}");
    let missing = undecided(&text, &cased);
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn the_scan_finds_a_made_up_variant() {
    let text = r#"
/// Every edit.
pub enum Command {
    /// Lane edits (`{` in a comment, too).
    Lane(LaneCmd),
    Record(RecordPass),
    Thaw { seq: SeqId, range: Option<(Tick, Tick)> },
}
pub enum LaneCmd {
    Remove {
        /// The lane, or not.
        lanes: Vec<(SeqId, LaneId)>,
    },
    #[allow(dead_code)]
    Freeze(u8, u8),
    Compact
}
pub enum FadeEdge { In, Out }
"#;
    let cased = ["LaneCmd::Remove", "Command::Record"].map(String::from);
    assert_eq!(
        undecided(text, &cased.into()),
        [
            "`Command::Thaw` has no case in tests/lock.rs. Decide whether a locked track refuses it.",
            "`LaneCmd::Freeze` has no case in tests/lock.rs. Decide whether a locked track refuses it.",
            "`LaneCmd::Compact` has no case in tests/lock.rs. Decide whether a locked track refuses it.",
        ]
    );
}

/// The lock is checked where commands are applied, so nothing else may
/// change a track. The files named here either run inside a command or
/// make no edit of the composer's: settling crossfades and marks, reading a
/// file, and the copy a bounce renders.
#[test]
fn tracks_change_only_inside_commands() {
    let allowed = [
        "document.rs",
        "crossfade.rs",
        "marks.rs",
        "thin.rs",
        "strip.rs",
        "midi_region.rs",
        "modify.rs",
        "file.rs",
        // A copy of the song for a render, which is never the song.
        "query/bounced.rs",
    ];
    let changes = [
        "lane_mut(",
        "seq_mut(",
        "put_sequence(",
        "insert_event(",
        "remove_event(",
        "replace_event(",
        "remove_lane(",
        "remove_take(",
    ];
    let mut wrong = vec![];
    let mut seen = 0;
    for (file, text) in sources(&src()) {
        let ok = file.starts_with("command/") || allowed.contains(&file.as_str());
        for (n, line) in uncommented(&text).lines().enumerate() {
            if changes.iter().any(|c| line.contains(c)) {
                seen += 1;
                if !ok {
                    wrong.push(format!("{file}:{}: {}", n + 1, line.trim()));
                }
            }
        }
    }
    assert!(seen > 50, "the scan finds the changes: {seen}");
    assert!(
        wrong.is_empty(),
        "a track changes outside commands, where no lock is checked:\n{}",
        wrong.join("\n")
    );
}

// ------------------------------------------------------------ single rules

#[test]
fn one_locked_track_refuses_the_whole_edit() {
    let s = song();
    let mut events = s.keys.notes.clone();
    events.extend(&s.bass.notes);
    let mut h = History::new(s.doc.clone());
    let c = Command::Event(EventCmd::Delete { events });
    let e = h.execute(&c, &ViewFilter::default()).unwrap_err();
    assert_eq!(e.to_string(), "Bass is locked. Nothing was changed.");
    assert_eq!(h.doc(), &s.doc);
    assert_eq!(h.undo_depth(), 0);
}

#[test]
fn undo_and_redo_pass_a_lock() {
    let s = song();
    let mut h = History::new(s.doc.clone());
    let filter = ViewFilter::default();
    let edit = Command::Event(EventCmd::Delete {
        events: s.keys.notes.clone(),
    });
    h.execute(&edit, &filter).unwrap();
    let edited = h.doc().clone();
    h.execute(&lock(MAIN, vec![s.keys.lane], true), &filter)
        .unwrap();
    let locked = h.doc().clone();
    h.undo().unwrap();
    assert_eq!(h.doc(), &edited);
    h.undo().unwrap();
    assert_eq!(h.doc(), &s.doc);
    h.redo().unwrap();
    assert_eq!(h.doc(), &edited);
    h.redo().unwrap();
    assert_eq!(h.doc(), &locked);
}

/// `(crossfade, fade in)` of a region.
fn crossfade(d: &Document, id: EventId) -> (bool, u64) {
    match &d.event(id).unwrap().0.body {
        EventBody::AudioRegion {
            crossfade, fade_in, ..
        } => (*crossfade, fade_in.length_frames),
        _ => panic!("no region"),
    }
}

#[test]
fn a_tempo_change_shortens_a_locked_crossfade() {
    let s = song();
    assert_eq!(crossfade(&s.doc, s.vox.b), (true, 44_100));
    // At 80 BPM the second region starts at 1.5 s of the first one's 2 s.
    let c = Command::Sequence(SequenceCmd::SetTempo {
        seq: MAIN,
        tempo: TempoMap::constant(Bpm::whole(80)).unwrap(),
    });
    let a = apply(&s.doc, &c).unwrap();
    assert_eq!(crossfade(&a.doc, s.vox.b), (true, 22_050));
    assert_eq!(a.report.warnings.len(), 2, "{:?}", a.report.warnings);
}

#[test]
fn an_unrelated_import_works_beside_a_locked_crossfade() {
    let s = song();
    // A crossfade longer than its overlap: any change to the
    // media pool settles it.
    let doc = with_lanes(&s.doc, |l| {
        for t in l.takes.iter_mut().filter(|_| l.id == s.vox.lane) {
            let long = t.events.values().find(|e| e.id == s.vox.b).cloned();
            if let Some(mut e) = long {
                if let EventBody::AudioRegion { fade_in, .. } = &mut e.body {
                    fade_in.length_frames = 60_000;
                }
                t.events.insert(e.key(), e);
            }
        }
    });
    let c = Command::Media(MediaCmd::Add {
        path: "Media/other.caf".into(),
        sample_rate: 48_000,
        channels: 2,
        length_frames: 48_000,
        content_hash: None,
        name: None,
        origin: None,
    });
    let a = apply(&doc, &c).unwrap();
    assert_eq!(a.doc.media().len(), doc.media().len() + 1);
    assert_eq!(crossfade(&a.doc, s.vox.b), (true, 44_100));
}

#[test]
fn a_use_on_a_locked_track_plays_edits_made_inside() {
    let s = song();
    let plays = |d: &Document, pitch: u8| {
        core_model::query::flatten(d, MAIN, None, &ViewFilter::default())
            .unwrap()
            .any(|r| {
                r.tick == Tick(16 * Q)
                    && matches!(r.body, EventBody::Note { pitch: p, .. } if p == pitch)
            })
    };
    let c = Command::Event(EventCmd::SetPitch {
        events: vec![s.inner_note],
        pitch: 71,
    });
    let d = apply(&s.doc, &c).unwrap().doc;
    assert!(plays(&s.doc, 60) && !plays(&s.doc, 71));
    assert!(plays(&d, 71));
    // Its own track there may be locked.
    let inside = s.doc.locate(s.inner_note).unwrap().lane;
    let d = apply(&s.doc, &lock(INNER, vec![inside], true)).unwrap().doc;
    let name = d.lane(INNER, inside).unwrap().name.clone();
    assert_eq!(apply(&d, &c).unwrap_err(), ModelError::TrackLocked { name });
}

/// A track that plays through a plug-in instrument, and its strip.
fn instrument_track(s: &Song, name: &str) -> (Document, LaneId, StripId) {
    let mut m = Maker(s.doc.clone());
    let lane = m.lane(name);
    m.run(Command::Lane(LaneCmd::SetDest {
        seq: MAIN,
        lane,
        dest: Some(s.dests[2]),
    }));
    let kind = StripKind::Instrument(s.dests[2]);
    let strip = m.0.mixer().find_kind(kind).unwrap();
    (m.0, lane, strip)
}

#[test]
fn automation_for_a_locked_track_is_refused() {
    let s = song();
    let refused = |d: &Document, target: AutomationTarget| -> Option<String> {
        let blocked = blocks_automation(d, MAIN, target);
        let pass = Command::Record(RecordPass {
            automation: vec![write(target)],
            ..RecordPass::default()
        });
        for c in [Command::WriteAutomation(write(target)), pass] {
            match apply(d, &c) {
                Ok(_) => assert_eq!(blocked, None, "{target:?}"),
                Err(ModelError::TrackLocked { name }) => assert_eq!(blocked, Some(name)),
                Err(e) => panic!("{target:?}: {e}"),
            }
        }
        blocked
    };
    let bass = Some("Bass".to_string());
    // Points on the locked track, whoever else may write them.
    assert_eq!(refused(&s.doc, s.bass.target), bass);
    assert_eq!(refused(&s.doc, s.keys.target), None);

    // No points anywhere: whether every track on the strip is locked.
    let (d, sub, strip) = instrument_track(&s, "Sub");
    let fader = AutomationTarget::StripFader(strip);
    let DestKind::PluginInstrument { slot } = &d.instruments()[&s.dests[2]].kind else {
        panic!("no instrument")
    };
    let param = AutomationTarget::PluginParam(slot.id, ParamId(1));
    let velocity = AutomationTarget::VelocityScale(s.dests[2]);
    let on_sub = [fader, param, velocity];
    for t in on_sub {
        assert_eq!(refused(&d, t), None);
    }
    let d = apply(&d, &lock(MAIN, vec![sub], true)).unwrap().doc;
    for t in on_sub {
        assert_eq!(refused(&d, t), Some("Sub".into()));
    }
    // Points on a track that plays nothing do not free it.
    let points = Command::Event(EventCmd::Insert {
        seq: MAIN,
        lane: s.lead,
        events: vec![EventSpec::new(Tick(0), EventBody::automation(fader, 0.1))],
    });
    let held = apply(&d, &points).unwrap().doc;
    assert_eq!(refused(&held, fader), Some("Sub".into()));
    // An unlocked track that shares the strip does.
    let share = Command::Lane(LaneCmd::SetDest {
        seq: MAIN,
        lane: s.keys.lane,
        dest: Some(s.dests[2]),
    });
    let shared = apply(&d, &share).unwrap().doc;
    for t in on_sub {
        assert_eq!(refused(&shared, t), None);
    }
    // Another sequence's tracks do not count.
    let spare = d.sequence(SPARE).unwrap().lanes[0].id;
    let elsewhere = Command::Lane(LaneCmd::SetDest {
        seq: SPARE,
        lane: spare,
        dest: Some(s.dests[2]),
    });
    let d = apply(&d, &elsewhere).unwrap().doc;
    assert_eq!(refused(&d, fader), Some("Sub".into()));
    assert_eq!(blocks_automation(&d, SPARE, fader), None);

    // A bus, the master and a VCA belong to no track.
    let own = [
        AutomationTarget::StripFader(s.buses[0]),
        AutomationTarget::StripFader(s.doc.mixer().master()),
        AutomationTarget::VcaFader(s.vca),
    ];
    for t in own {
        assert_eq!(refused(&d, t), None);
    }
    // Until a locked track holds their points.
    let mut m = Maker(unlocked(&s.doc));
    for t in own {
        m.event(MAIN, s.bass.lane, 0, EventBody::automation(t, 0.5));
    }
    m.run(lock(MAIN, vec![s.bass.lane], true));
    for t in own {
        assert_eq!(refused(&m.0, t), bass);
    }
}

/// `doc` with `f` run on every event of the active take of track `lane`.
fn with_events(doc: &Document, lane: LaneId, f: impl Fn(&mut Event)) -> Document {
    with_lanes(doc, |l| {
        let active = l.active_take;
        if l.id != lane {
            return;
        }
        for t in l.takes.iter_mut().filter(|t| t.id == active) {
            for mut e in t.events.values().cloned().collect::<Vec<_>>() {
                f(&mut e);
                t.events.insert(e.key(), e);
            }
        }
    })
}

/// A locked track is heard through the destinations of its single notes,
/// drum rows and pattern rows too. An unlocked one frees only the channel
/// it plays as a whole.
#[test]
fn a_locked_track_is_heard_through_all_its_destinations() {
    let s = song();
    let plug = s.dests[2];
    let strip = |k| s.doc.mixer().find_kind(k).unwrap();
    let fader = AutomationTarget::StripFader(strip(StripKind::Instrument(plug)));
    let on_plug = [fader, AutomationTarget::VelocityScale(plug)];
    let blocked = |d: &Document, want: Option<&str>| {
        for t in on_plug {
            let want = want.map(String::from);
            assert_eq!(blocks_automation(d, MAIN, t), want, "{t:?}");
            match (apply(d, &Command::WriteAutomation(write(t))), want) {
                (Ok(_), None) => {}
                (Err(e), Some(name)) => assert_eq!(e, ModelError::TrackLocked { name }),
                (got, want) => panic!("{t:?}: {:?}, not {want:?}", got.map(|_| ())),
            }
        }
    };
    let note_to = |d: &Document, t: &Midi| {
        let id = t.notes[0];
        with_events(d, t.lane, |e| {
            if e.id == id {
                e.dest = Some(plug);
            }
        })
    };
    let row_to = |d: &Document, t: &Midi| {
        with_lanes(d, |l| {
            if l.id == t.lane {
                l.drum.as_mut().unwrap().rows[0].dest = Some(plug);
            }
        })
    };
    let pattern_to = |d: &Document, t: &Midi| {
        with_events(d, t.lane, |e| {
            if let EventBody::MidiRegion { pattern, .. } = &mut e.body {
                *pattern = Some(Arc::new(StepPattern {
                    phase: Tick(0),
                    swing: 50,
                    rows: vec![StepRow {
                        id: StepRowId(0),
                        name: "Kick".into(),
                        note: 36,
                        dest: Some(plug),
                        mute: false,
                        size: StepSize::Sixteenth,
                        hit_len: 50,
                        steps: vec![Step {
                            velocity: 0,
                            repeats: 1,
                        }],
                    }],
                }));
            }
        })
    };
    blocked(&s.doc, None);
    blocked(&note_to(&s.doc, &s.bass), Some("Bass"));
    blocked(&row_to(&s.doc, &s.bass), Some("Bass"));
    blocked(&pattern_to(&s.doc, &s.bass), Some("Bass"));
    // Nothing to protect on an unlocked track, and one note there does not
    // free the channel.
    blocked(&note_to(&s.doc, &s.keys), None);
    blocked(&note_to(&note_to(&s.doc, &s.bass), &s.keys), Some("Bass"));
    // A take that does not play is not heard.
    let silent = with_lanes(&s.doc, |l| {
        let active = l.active_take;
        if l.id != s.bass.lane {
            return;
        }
        for t in l.takes.iter_mut().filter(|t| t.id != active) {
            for mut e in t.events.values().cloned().collect::<Vec<_>>() {
                e.dest = Some(plug);
                t.events.insert(e.key(), e);
            }
        }
    });
    blocked(&silent, None);

    // Keys as a whole frees it, until its output path is its channel.
    let mut m = Maker(note_to(&s.doc, &s.bass));
    m.run(Command::Lane(LaneCmd::SetDest {
        seq: MAIN,
        lane: s.keys.lane,
        dest: Some(plug),
    }));
    blocked(&m.0, None);
    m.run(Command::Lane(LaneCmd::SetOutput {
        seq: MAIN,
        lane: s.keys.lane,
        output: Some(s.outs[2]),
    }));
    assert_eq!(blocks_automation(&m.0, MAIN, fader), Some("Bass".into()));
    // Its notes still play the destination, whose velocities are no
    // channel's.
    let velocity = AutomationTarget::VelocityScale(plug);
    assert_eq!(blocks_automation(&m.0, MAIN, velocity), None);
}

/// Co-Producer's marks settle after the check: they leave the name of a
/// locked track alone, whatever it is.
#[test]
fn co_producer_does_not_rename_a_locked_track() {
    let s = song();
    let name = |h: &History| h.doc().lane(MAIN, s.vox.lane).unwrap().name.clone();
    // Marked, without the ending: no command makes it, a file may hold it.
    let mut h = History::new(s.doc.clone());
    h.set_acting(true).unwrap();
    let delete = |id: EventId| Command::Event(EventCmd::Delete { events: vec![id] });
    h.execute(&delete(s.keys.notes[0]), &ViewFilter::default())
        .unwrap();
    assert_eq!(name(&h), "Vox");
    assert!(h.doc().lane(MAIN, s.vox.lane).unwrap().co_producer);
    // An unlocked one still gets it.
    let keys = &h.doc().lane(MAIN, s.keys.lane).unwrap().name;
    assert_eq!(keys, "Keys (Co-Producer)");
    h.execute(&lock(MAIN, vec![s.vox.lane], false), &ViewFilter::default())
        .unwrap();
    h.execute(&delete(s.keys.notes[1]), &ViewFilter::default())
        .unwrap();
    assert_eq!(name(&h), "Vox (Co-Producer)");
}

// ----------------------------------------------------------- random orders

thread_local! {
    static SONG: (Song, Vec<Case>) = {
        let s = song();
        let cases = cases(&s);
        (s, cases)
    };
}

#[derive(Debug, Clone)]
enum Op {
    /// One of [`cases`], by index.
    Run(prop::sample::Index),
    /// Locks or unlocks one track of any sequence.
    Lock(prop::sample::Index, bool),
    Undo,
}

fn random_ops() -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![
        8 => any::<prop::sample::Index>().prop_map(Op::Run),
        3 => (any::<prop::sample::Index>(), any::<bool>()).prop_map(|(i, on)| Op::Lock(i, on)),
        1 => Just(Op::Undo),
    ];
    prop::collection::vec(op, 1..16)
}

/// What works changes no locked track, and what is refused changes nothing.
fn run_in_order(s: &Song, cases: &[Case], ops: &[Op], acting: bool) -> Result<(), TestCaseError> {
    let mut h = History::new(s.doc.clone());
    h.set_acting(acting).unwrap();
    for op in ops {
        let cmd = match op {
            Op::Run(i) => {
                let case = i.get(cases);
                h.set_selection(case.selection.clone());
                case.cmd.clone()
            }
            Op::Lock(i, on) => {
                let seqs = h.doc().sequences().values();
                let all: Vec<(SeqId, LaneId)> = seqs
                    .flat_map(|s| s.lanes.iter().map(|l| (s.id, l.id)))
                    .collect();
                if all.is_empty() {
                    continue;
                }
                let (seq, lane) = *i.get(&all);
                lock(seq, vec![lane], *on)
            }
            Op::Undo => {
                let _ = h.undo();
                continue;
            }
        };
        let was = h.doc().clone();
        let (selection, depth) = (h.selection().clone(), h.undo_depth());
        if h.execute(&cmd, &ViewFilter::default()).is_err() {
            prop_assert!(h.doc() == &was, "refused, but changed the song: {:?}", cmd);
            prop_assert_eq!(h.selection(), &selection, "refused: {:?}", cmd);
            prop_assert_eq!(h.undo_depth(), depth, "refused: {:?}", cmd);
            continue;
        }
        let (armed, now) = (
            locked_and_armed(&was, &was),
            locked_and_armed(h.doc(), &was),
        );
        prop_assert!(now.is_subset(&armed), "armed a locked track: {:?}", cmd);
        // The tempo is free, and settles crossfades on locked tracks.
        if matches!(cmd, Command::Sequence(SequenceCmd::SetTempo { .. })) {
            continue;
        }
        let rescaled = rule(&cmd) == LockRule::Rescales;
        prop_assert!(
            locked_tracks(&was, &was, rescaled) == locked_tracks(h.doc(), &was, rescaled),
            "changed a locked track: {:?}",
            cmd
        );
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    /// Every command there is, in any order and with any tracks locked, by
    /// hand or by Co-Producer.
    #[test]
    fn no_order_of_commands_changes_a_locked_track(ops in random_ops(), acting: bool) {
        SONG.with(|(s, cases)| run_in_order(s, cases, &ops, acting))?;
    }
}
