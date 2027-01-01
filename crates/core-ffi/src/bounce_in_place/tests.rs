//! The renders of a bounce, and what their sound depends on. The sentences
//! are tested through a session, in `tests/bounce_in_place.rs`.

use super::depends::Whose;
use super::stale::Stale;
use super::*;
use core_engine::fixtures::{Builder, Q};
use core_model::automation::{SendIndex, fader_norm};
use core_model::command::looper::LoopChange;
use core_model::command::{GroupCmd, LaneCmd, MixerCmd, NewLoop, NewMedia, RegionCmd, SequenceCmd};
use core_model::event::{EventSpec, Fade};
use core_model::ids::{AnyId, DestId, VcaId};
use core_model::input_fx::{Arp, InputFx, InputFxKind};
use core_model::lane::FxActsOn;
use core_model::looper::LoopUnit;
use core_model::mixer::{AuxSend, Output, ParamId, PluginRef};
use core_model::sequence::Marker;
use core_model::time::Tick;

struct Song {
    b: Builder,
    seq: SeqId,
}

/// A track, its instrument and its channel.
#[derive(Clone, Copy)]
struct Track {
    lane: LaneId,
    dest: DestId,
    strip: StripId,
}

fn plugin(name: &str) -> PluginRef {
    PluginRef::from_legacy(name)
}

fn note(beat: i64, beats: i64) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::note(60, 100, Tick(beats * Q)))
}

impl Song {
    /// One audio track, "Vox", with two beats of audio at beat 0.
    fn new() -> (Song, LaneId, StripId) {
        let mut b = Builder::new();
        let (seq, vox) = b.sequence("Song", "Vox", None).unwrap();
        let mut s = Song { b, seq };
        s.audio(vox, 0);
        let path = s.doc().lane(seq, vox).unwrap().audio_out.unwrap();
        let strip = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
        (s, vox, strip)
    }

    fn doc(&self) -> &Document {
        self.b.doc()
    }

    fn run(&mut self, c: Command) -> Vec<AnyId> {
        self.b.run(c).unwrap().created
    }

    fn mixer(&mut self, c: MixerCmd) -> Vec<AnyId> {
        self.run(Command::Mixer(c))
    }

    /// Two beats of audio at `beat`.
    fn audio(&mut self, lane: LaneId, beat: i64) -> EventId {
        let n = self.doc().media().len();
        let path = format!("Media/{n}.caf");
        let m = self.b.media(&path, 48_000, 2).unwrap();
        let none = Fade::default();
        let at = beat * Q;
        self.b
            .region(self.seq, lane, at, m, 0, 48_000, 0.0, none, none)
            .unwrap()
    }

    fn on(&mut self, name: &str, dest: DestId) -> LaneId {
        let lane = self.b.lane(self.seq, name, Some(dest)).unwrap();
        self.notes(lane, vec![note(0, 1)]);
        lane
    }

    /// A track with a note, on an instrument of its own.
    fn track(&mut self, name: &str) -> Track {
        let (dest, _) = self.b.plugin_dest(name, plugin(name)).unwrap();
        let lane = self.on(name, dest);
        let strip = self.b.strip_of(StripKind::Instrument(dest)).unwrap();
        Track { lane, dest, strip }
    }

    fn notes(&mut self, lane: LaneId, events: Vec<EventSpec>) {
        let seq = self.seq;
        self.run(Command::Event(core_model::command::EventCmd::Insert {
            seq,
            lane,
            events,
        }));
    }

    /// A MIDI region with a note.
    fn region(&mut self, lane: LaneId, beat: i64, beats: i64) -> EventId {
        let seq = self.seq;
        self.run(Command::Region(RegionCmd::Insert {
            seq,
            lane,
            tick: Tick(beat * Q),
            length: Tick(beats * Q),
            name: None,
            events: vec![note(beat, 1)],
        }));
        let take = self.doc().lane(seq, lane).unwrap().active().unwrap();
        let found = take
            .events
            .values()
            .find(|e| e.tick == Tick(beat * Q) && matches!(e.body, EventBody::MidiRegion { .. }));
        found.unwrap().id
    }

    /// An effect on `on` that listens to `from`.
    fn key(&mut self, on: StripId, from: StripId) -> PluginInstanceId {
        let slot = self.b.insert(on, plugin("Compressor")).unwrap();
        self.mixer(MixerCmd::SetSidechain {
            slot,
            source: Some(from),
        });
        slot
    }

    fn send(&mut self, strip: StripId, to: StripId) {
        let send = AuxSend::new(to);
        self.mixer(MixerCmd::AddSend { strip, send });
    }

    /// A VCA of `strip` alone, at 0 dB.
    fn vca(&mut self, strip: StripId) -> VcaId {
        let made = self.run(Command::Groups(GroupCmd::NewVca {
            name: "All".into(),
            colour: core_model::mixer::Swatch::Red,
            members: vec![strip],
        }));
        let AnyId::Vca(vca) = made[0] else {
            panic!("{made:?}")
        };
        vca
    }

    fn effects(&mut self, lane: LaneId, chain: Vec<InputFx>) {
        let seq = self.seq;
        self.run(Command::Lane(LaneCmd::SetInputFx { seq, lane, chain }));
        let acts_on = FxActsOn::Playback;
        self.run(Command::Lane(LaneCmd::SetFxActsOn { seq, lane, acts_on }));
    }

    fn mute(&mut self, lane: LaneId, mute: bool) {
        let seq = self.seq;
        self.run(Command::Lane(LaneCmd::SetFlags {
            seq,
            lane,
            mute: Some(mute),
            solo: None,
            arm: None,
        }));
    }

    /// A looper on `strip` with a loop that is on.
    fn looper(&mut self, strip: StripId) -> PluginInstanceId {
        let looper = core_host::builtin::looper::looper_ref();
        let slot = self.b.insert(strip, looper).unwrap();
        self.layer(slot, 0);
        slot
    }

    /// Where a loop goes.
    fn route(&mut self, slot: PluginInstanceId, loop_: u8, output: Option<Output>) {
        let change = LoopChange::Output(output);
        self.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_,
            change,
        }));
    }

    fn layer(&mut self, slot: PluginInstanceId, loop_: u8) {
        let seq = self.seq;
        let n = self.doc().media().len();
        self.run(Command::Looper(LooperCmd::AddLayer {
            slot,
            seq,
            loop_,
            media: NewMedia {
                path: format!("Media/Loops/{n}.caf"),
                sample_rate: 48_000,
                channels: 2,
                length_frames: 48_000,
                content_hash: "00".into(),
                name: format!("Loop {}", loop_ + 1),
            },
            row: NewLoop {
                unit: LoopUnit::Beats,
                count: 0,
                beats: Some(2),
                frames_exact: 48_000.0,
                rate: 48_000.0,
                bpm: 120.0,
                beats_per_bar: 4,
                offset_beats: 0.0,
                on: true,
                speed: 1.0,
                reversed: false,
            },
        }));
    }

    fn ask(&self, lanes: &[LaneId], regions: &[EventId]) -> InPlaceRequestRow {
        InPlaceRequestRow {
            seq: self.seq.0,
            lanes: lanes.iter().map(|l| l.0).collect(),
            regions: regions.iter().map(|r| r.0).collect(),
        }
    }

    fn depends(&self, parts: &[Part]) -> Depends {
        let rate = self.doc().settings().format.sample_rate;
        depends(self.doc(), self.seq, parts, rate, TAIL, &nothing())
    }

    #[track_caller]
    fn plan(&self, lanes: &[LaneId]) -> InPlacePlan {
        plan(self.doc(), &self.ask(lanes, &[]), &nothing(), TAIL).unwrap()
    }

    #[track_caller]
    fn plan_regions(&self, regions: &[EventId]) -> InPlacePlan {
        plan(self.doc(), &self.ask(&[], regions), &nothing(), TAIL).unwrap()
    }
}

/// The longest tail: five seconds, or ten beats.
const TAIL: u64 = 240_000;

/// All plug-ins and files are there.
fn nothing() -> Gone<'static> {
    static SLOTS: BTreeSet<PluginInstanceId> = BTreeSet::new();
    static MEDIA: BTreeMap<MediaId, OfflineReasonRow> = BTreeMap::new();
    Gone {
        slots: &SLOTS,
        media: &MEDIA,
    }
}

/// Which channels each pass takes.
fn taken_by(p: &InPlacePlan) -> Vec<Vec<StripId>> {
    let strips = |x: &Pass| x.strips.iter().map(|(_, s)| *s).collect();
    p.passes.iter().map(strips).collect()
}

fn has_loops(doc: &Document, strip: StripId) -> bool {
    loopers(doc.mixer(), strip).next().is_some()
}

#[test]
fn a_synth_track_and_an_audio_track_share_a_pass() {
    let (mut s, vox, path) = Song::new();
    let pad = s.track("Pad");
    // Chosen in another order: they go by their place in the song.
    let p = s.plan(&[pad.lane, vox]);
    let lanes: Vec<LaneId> = p.parts.iter().map(|p| p.lane).collect();
    assert_eq!(lanes, [vox, pad.lane]);
    assert_eq!(p.passes.len(), 1);
    assert_eq!(p.passes[0].parts, p.parts);
    assert_eq!(p.passes[0].strips, [(0, path), (1, pad.strip)]);
    assert_eq!((p.seq, p.rate), (s.seq, 48_000));
}

#[test]
fn two_tracks_on_one_instrument_take_two_passes() {
    let (mut s, vox, path) = Song::new();
    let pad = s.track("Pad");
    let lead = s.on("Lead", pad.dest);
    let p = s.plan(&[pad.lane, lead]);
    assert_eq!(taken_by(&p), [[pad.strip], [pad.strip]]);
    assert_eq!(p.passes[0].parts, [p.parts[0].clone()]);
    assert_eq!(p.passes[1].parts, [p.parts[1].clone()]);
    assert_eq!(p.passes[1].strips, [(1, pad.strip)]);
    // Another track goes with the first; a track that is not bounced is only
    // left out.
    let p = s.plan(&[vox, pad.lane, lead]);
    assert_eq!(taken_by(&p), [vec![path, pad.strip], vec![pad.strip]]);
    assert_eq!(taken_by(&s.plan(&[vox, pad.lane])), [[path, pad.strip]]);
}

#[test]
fn a_muted_track_has_a_pass_and_a_copy_of_its_own() {
    let (mut s, vox, path) = Song::new();
    let kick = s.track("Kick");
    let bass = s.track("Bass");
    s.key(bass.strip, kick.strip);
    s.mute(kick.lane, true);
    let p = s.plan(&[vox, kick.lane, bass.lane]);
    assert_eq!(
        taken_by(&p),
        [vec![path, bass.strip], vec![kick.strip]],
        "the kick does not duck the bass in the song"
    );
    let muted = |x: &Pass| x.doc.lane(s.seq, kick.lane).unwrap().mute;
    assert_eq!(
        p.passes.iter().map(muted).collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn a_key_that_would_be_cut_has_a_pass_of_its_own() {
    for through_bus in [false, true] {
        let (mut s, _, _) = Song::new();
        let kick = s.track("Kick");
        let bass = s.track("Bass");
        let from = if through_bus {
            let bus = s.b.bus("Key").unwrap();
            s.send(kick.strip, bus);
            bus
        } else {
            kick.strip
        };
        let slot = s.key(bass.strip, from);
        let both = [kick.lane, bass.lane];
        // All of the key plays.
        assert_eq!(taken_by(&s.plan(&both)), [[kick.strip, bass.strip]]);
        // Of the snare on the same channel nothing would be heard.
        s.on("Snare", kick.dest);
        assert_eq!(taken_by(&s.plan(&both)), [[kick.strip], [bass.strip]]);
        s.mixer(MixerCmd::SetBypass { slot, bypass: true });
        assert_eq!(taken_by(&s.plan(&both)), [[kick.strip, bass.strip]]);
    }
}

#[test]
fn regions_of_a_key_cut_it_too() {
    let (mut s, _, _) = Song::new();
    let kick = s.track("Kick");
    let bass = s.track("Bass");
    s.key(bass.strip, kick.strip);
    let (a, b) = (s.region(kick.lane, 4, 2), s.region(bass.lane, 4, 2));
    let p = s.plan_regions(&[a, b]);
    assert_eq!(taken_by(&p), [[kick.strip], [bass.strip]]);
    // The same regions where nothing listens.
    let (c, d) = (s.track("C"), s.track("D"));
    let (e, f) = (s.region(c.lane, 4, 2), s.region(d.lane, 4, 2));
    assert_eq!(s.plan_regions(&[e, f]).passes.len(), 1);
}

#[test]
fn loops_go_from_the_channels_taken_only() {
    let (mut s, vox, path) = Song::new();
    let kick = s.track("Kick");
    let bass = s.track("Bass");
    s.key(bass.strip, kick.strip);
    s.looper(kick.strip);
    s.looper(path);
    let p = s.plan(&[bass.lane]);
    assert!(has_loops(&p.passes[0].doc, kick.strip), "a key's stay");
    let p = s.plan(&[vox]);
    assert!(!has_loops(&p.passes[0].doc, path));
    assert!(has_loops(&p.passes[0].doc, kick.strip));
    // The bass hears the kick's loops, which the kick's file is without.
    let p = s.plan(&[kick.lane, bass.lane]);
    assert_eq!(taken_by(&p), [[kick.strip], [bass.strip]]);
    assert!(!has_loops(&p.passes[0].doc, kick.strip));
    assert!(has_loops(&p.passes[1].doc, kick.strip));
}

#[test]
fn the_outputs_of_an_instrument_stay_together() {
    let (mut s, _, _) = Song::new();
    let drums = s.track("Drums");
    s.on("More", drums.dest);
    let made = s.mixer(MixerCmd::AddInstrumentOutput {
        dest: drums.dest,
        index: 1,
        name: "Drums 2".into(),
    });
    let AnyId::Strip(two) = made[0] else {
        panic!("{made:?}")
    };
    // The notes of both come in one channel: a pass without it takes nothing
    // away from the other.
    s.key(drums.strip, two);
    let p = s.plan(&[drums.lane]);
    assert_eq!(taken_by(&p), [[drums.strip, two]]);
}

#[test]
fn regions_that_overlap_are_in_the_plan() {
    let (mut s, vox, _) = Song::new();
    let first = s.audio(vox, 8);
    let second = s.audio(vox, 9);
    let p = s.plan_regions(&[second]);
    let both = Part {
        lane: vox,
        regions: Some(BTreeSet::from([first, second])),
    };
    assert_eq!(p.parts, [both]);
    assert_eq!(p.passes[0].parts, p.parts);
}

/// Bass, ducked by Kick, whose channel also gets the bus Room; Other is
/// heard by neither.
struct Ducked {
    s: Song,
    bass: Track,
    kick: Track,
    other: Track,
    room: StripId,
    slot: PluginInstanceId,
    parts: Vec<Part>,
}

fn short() -> Ducked {
    let (mut s, _, _) = Song::new();
    let bass = s.track("Bass");
    let kick = s.track("Kick");
    let other = s.track("Other");
    let room = s.b.bus("Room").unwrap();
    let key = s.b.bus("Key").unwrap();
    for from in [kick.strip, room] {
        let output = Output::Bus(key);
        s.mixer(MixerCmd::SetOutput {
            strip: from,
            output,
        });
    }
    let slot = s.key(bass.strip, key);
    let parts = s.plan(&[bass.lane]).parts;
    Ducked {
        s,
        bass,
        kick,
        other,
        room,
        slot,
        parts,
    }
}

/// The same in a song that ends long after the bass and its tail.
fn ducked() -> Ducked {
    let mut x = short();
    x.s.notes(x.other.lane, vec![note(40, 1)]);
    x
}

impl Ducked {
    fn depends(&self) -> Depends {
        self.s.depends(&self.parts)
    }
}

/// Whether what the bass depends on stays the same through `edit`.
fn same(edit: impl FnOnce(&mut Ducked)) -> bool {
    let mut x = ducked();
    let before = x.depends();
    assert!(before == x.depends());
    edit(&mut x);
    before == x.depends()
}

fn arp(latch: bool) -> InputFx {
    InputFx::new(InputFxKind::Arpeggiator(Arp {
        latch,
        ..Arp::default()
    }))
}

fn gain(strip: StripId) -> MixerCmd {
    MixerCmd::SetGain {
        strip,
        gain_db: -6.0,
    }
}

fn move_at(target: AutomationTarget) -> Vec<EventSpec> {
    vec![EventSpec::new(
        Tick(Q),
        EventBody::automation(target, fader_norm(-6.0)),
    )]
}

#[test]
fn depends_ignores() {
    assert!(same(|x| drop(x.s.mixer(gain(x.bass.strip)))), "its fader");
    assert!(
        same(|x| {
            let strip = x.bass.strip;
            x.s.mixer(MixerCmd::SetPan { strip, pan: 0.5 });
        }),
        "its pan"
    );
    assert!(
        same(|x| {
            let (seq, lane, strip) = (x.s.seq, x.bass.lane, x.bass.strip);
            let name = "Low".to_string();
            x.s.mixer(MixerCmd::RenameStrip {
                strip,
                name: name.clone(),
            });
            x.s.run(Command::Lane(LaneCmd::Rename { seq, lane, name }));
        }),
        "its name"
    );
    assert!(
        same(|x| x.s.notes(x.other.lane, vec![note(2, 1)])),
        "a note that reaches no key"
    );
    assert!(
        same(|x| {
            let seq = x.s.seq;
            let marker = Marker {
                tick: Tick(4 * Q),
                name: "Verse".into(),
            };
            x.s.run(Command::Sequence(SequenceCmd::SetMarkers {
                seq,
                markers: [marker].into_iter().collect(),
            }));
        }),
        "a marker"
    );
    assert!(same(|x| x.s.mute(x.bass.lane, true)), "its mute");
    assert!(
        same(|x| {
            let hall = x.s.b.bus("Hall").unwrap();
            x.s.send(x.bass.strip, hall);
        }),
        "its sends"
    );
    assert!(
        same(|x| {
            let moves = move_at(AutomationTarget::StripFader(x.bass.strip));
            x.s.notes(x.bass.lane, moves);
        }),
        "its fader's moves"
    );
    assert!(
        same(|x| {
            x.s.on("Lead", x.bass.dest);
        }),
        "another track's note on its channel, which no pass plays"
    );
    assert!(
        same(|x| {
            let hall = x.s.b.bus("Hall").unwrap();
            x.s.send(x.kick.strip, hall);
            let level = AutomationTarget::SendLevel(x.kick.strip, SendIndex(0));
            x.s.notes(x.other.lane, move_at(level));
        }),
        "a key's send to where the bass does not listen"
    );
    assert!(
        same(|x| {
            let send = AuxSend {
                enabled: false,
                ..AuxSend::new(x.room)
            };
            let strip = x.kick.strip;
            x.s.mixer(MixerCmd::AddSend { strip, send });
        }),
        "a key's send that is off"
    );
    assert!(
        same(|x| {
            x.s.vca(x.kick.strip);
        }),
        "a VCA at 0 dB on a key"
    );
}

/// What is written as automation and not in the song yet.
#[test]
fn what_is_written_is_heard() {
    use AutomationTarget as T;
    let mut x = ducked();
    let (kick, bass, other) = (x.kick.strip, x.bass.strip, x.other.strip);
    x.s.send(kick, x.room);
    let hall = x.s.b.bus("Hall").unwrap();
    x.s.send(kick, hall);
    let (on_key, on_other) = (x.s.vca(kick), x.s.vca(other));
    let heard = |parts: &[Part], target| ridden(x.s.doc(), x.s.seq, parts, TAIL, &[target]);
    for (what, target, want) in [
        ("a key's fader", T::StripFader(kick), true),
        ("a key's pan", T::StripPan(kick), true),
        ("a key's mute", T::StripMute(kick), true),
        ("a send to a key", T::SendLevel(kick, SendIndex(0)), true),
        ("another send", T::SendLevel(kick, SendIndex(1)), false),
        ("a VCA on a key", T::VcaFader(on_key), true),
        ("another VCA", T::VcaFader(on_other), false),
        ("any solo", T::StripSolo(other), true),
        ("its own fader", T::StripFader(bass), false),
        ("another fader", T::StripFader(other), false),
    ] {
        let stale = heard(&x.parts, target) != Stale::default();
        assert_eq!(stale, want, "{what}");
    }
    let alone = [Part {
        lane: x.other.lane,
        regions: None,
    }];
    let solo = heard(&alone, T::StripSolo(kick));
    assert!(solo == Stale::default(), "a solo, with no key");
}

/// What the user is told when `change` is made while the bass is bounced.
fn told(mut x: Ducked, change: impl FnOnce(&mut Ducked)) -> String {
    let before = x.depends();
    let alike = Alike::new(x.s.doc(), &[x.slot].into());
    change(&mut x);
    let stale = changed(&before, x.depends(), &alike, &BTreeSet::new());
    let key = |s| strip_name(x.s.doc(), s);
    stale.sentence(&["Bass".into()], key).unwrap_or_default()
}

#[test]
fn the_user_is_told_what_changed() {
    let source = "Bass changed while it was being bounced, so nothing was added.";
    let key = |name: &str| {
        format!(
            "{name}, which Bass listens to, changed while Bass was being bounced, \
             so nothing was added."
        )
    };
    let end = "The song's end moved while Bass was being bounced, so nothing was added. Try again.";
    let bass_note = |x: &mut Ducked| x.s.notes(x.bass.lane, vec![note(2, 1)]);
    let kick_note = |x: &mut Ducked| x.s.notes(x.kick.lane, vec![note(2, 1)]);
    assert_eq!(told(ducked(), |_| {}), "");
    assert_eq!(told(ducked(), bass_note), source);
    assert_eq!(told(ducked(), kick_note), key("Kick"));
    let fader = |x: &mut Ducked| drop(x.s.mixer(gain(x.kick.strip)));
    assert_eq!(told(ducked(), fader), key("Kick"));
    let muted = |x: &mut Ducked| x.s.mute(x.kick.lane, true);
    assert_eq!(told(ducked(), muted), key("Kick"));
    let sent = |x: &mut Ducked| x.s.send(x.other.strip, x.room);
    assert_eq!(told(ducked(), sent), key("Other"));
    let moves = |x: &mut Ducked| {
        let target = AutomationTarget::StripFader(x.kick.strip);
        x.s.notes(x.other.lane, move_at(target));
    };
    assert_eq!(told(ducked(), moves), key("Kick"));
    let vca = |x: &mut Ducked| {
        let (vca, gain_db) = (x.s.vca(x.kick.strip), -6.0);
        x.s.run(Command::Groups(GroupCmd::SetVcaLevel { vca, gain_db }));
    };
    assert_eq!(told(ducked(), vca), key("Kick"));
    let bypassed = |x: &mut Ducked| {
        let (slot, bypass) = (x.slot, true);
        x.s.mixer(MixerCmd::SetBypass { slot, bypass });
    };
    assert_eq!(told(ducked(), bypassed), source);
    // The source comes first.
    let both = |x: &mut Ducked| {
        kick_note(x);
        bass_note(x);
    };
    assert_eq!(told(ducked(), both), source);
    // A song that ends inside the tail, made longer from another track, and
    // from the key.
    let longer = |x: &mut Ducked| x.s.notes(x.other.lane, vec![note(5, 1)]);
    assert_eq!(told(short(), longer), end);
    let later = |x: &mut Ducked| {
        x.s.notes(x.kick.lane, vec![note(5, 1)]);
    };
    assert_eq!(told(short(), later), end);
    let earlier = |x: &mut Ducked| {
        kick_note(x);
        longer(x);
    };
    assert_eq!(told(short(), earlier), key("Kick"));
}

/// Several parts are one sentence.
#[test]
fn the_user_is_told_of_all_the_parts() {
    let names = ["Bass".to_string(), "Pad".to_string()];
    let told = |parts: &[(usize, &[Whose])]| {
        let mut stale = Stale::default();
        for (i, whose) in parts {
            stale.add(*i, whose.iter().copied());
        }
        stale.sentence(&names, |s| format!("K{}", s.0)).unwrap()
    };
    let (one, two) = (Whose::Key(StripId(1)), Whose::Key(StripId(2)));
    assert_eq!(
        told(&[(0, &[one, two]), (1, &[one])]),
        "K1 and K2, which Bass and Pad listen to, changed while Bass and Pad were being \
         bounced, so nothing was added."
    );
    assert_eq!(
        told(&[(0, &[one]), (1, &[Whose::Source, two])]),
        "Pad changed while it was being bounced, so nothing was added."
    );
    assert_eq!(
        told(&[(0, &[]), (1, &[])]),
        "The song's end moved while Bass and Pad were being bounced, so nothing was added. \
         Try again."
    );
}

#[test]
fn depends_sees() {
    assert!(
        !same(|x| x.s.notes(x.bass.lane, vec![note(2, 1)])),
        "a source note"
    );
    assert!(
        !same(|x| {
            let params = vec![(ParamId(1), 0.5)];
            let slot = x.slot;
            x.s.mixer(MixerCmd::SetPluginParams { slot, params });
        }),
        "a plug-in parameter"
    );
    assert!(
        !same(|x| x.s.notes(x.kick.lane, vec![note(2, 1)])),
        "a key's note"
    );
    assert!(!same(|x| drop(x.s.mixer(gain(x.kick.strip)))), "its fader");
    assert!(
        !same(|x| x.s.send(x.other.strip, x.room)),
        "a send into the key's bus"
    );
    assert!(
        !same(|x| x.s.b.tempo(x.s.seq, &[(0, 121, false)]).unwrap()),
        "the tempo"
    );
}

#[test]
fn depends_sees_the_rest_that_is_heard() {
    assert!(
        !same(|x| {
            let (slot, bypass) = (x.slot, true);
            x.s.mixer(MixerCmd::SetBypass { slot, bypass });
        }),
        "a bypass"
    );
    assert!(!same(|x| x.s.mute(x.kick.lane, true)), "a key's mute");
    assert!(
        !same(|x| {
            let moves = move_at(AutomationTarget::StripFader(x.kick.strip));
            x.s.notes(x.other.lane, moves);
        }),
        "a key's fader moves, on any track"
    );
    assert!(
        !same(|x| {
            let (vca, gain_db) = (x.s.vca(x.kick.strip), -6.0);
            x.s.run(Command::Groups(GroupCmd::SetVcaLevel { vca, gain_db }));
        }),
        "a VCA on a key"
    );
    assert!(
        !same(|x| {
            let (vca, mute) = (x.s.vca(x.kick.strip), true);
            x.s.run(Command::Groups(GroupCmd::SetVcaMute { vca, mute }));
        }),
        "a VCA's mute"
    );
    assert!(
        !same(|x| {
            let vca = x.s.vca(x.kick.strip);
            x.s.notes(x.other.lane, move_at(AutomationTarget::VcaFader(vca)));
        }),
        "a VCA's moves"
    );
    assert!(
        !same(|x| {
            x.s.effects(x.bass.lane, vec![arp(false)]);
        }),
        "its MIDI effects"
    );
    let x = ducked();
    let (doc, seq) = (x.s.doc(), x.s.seq);
    assert!(
        x.depends() != depends(doc, seq, &x.parts, 44_100, TAIL, &nothing()),
        "the rate"
    );
    assert!(
        x.depends() != depends(doc, SeqId(99), &x.parts, 48_000, TAIL, &nothing()),
        "a sequence that is gone"
    );
}

/// A region put over a bounced one covers part of it.
#[test]
fn depends_sees_a_region_that_overlaps_now() {
    let (mut s, vox, _) = Song::new();
    // The song ends long after it.
    let end = s.track("End");
    s.notes(end.lane, vec![note(40, 1)]);
    let first = s.audio(vox, 8);
    let parts = s.plan_regions(&[first]).parts;
    let of = |s: &Song| s.depends(&parts);
    let before = of(&s);
    s.audio(vox, 12);
    assert!(before == of(&s), "one that only follows");
    s.audio(vox, 9);
    assert!(before != of(&s));
}

/// A kick that ducks the bass is a key, also when both are bounced.
#[test]
fn a_source_that_keys_another_is_seen_as_a_key() {
    let mut x = ducked();
    x.parts = x.s.plan(&[x.bass.lane, x.kick.lane]).parts;
    let before = x.depends();
    x.s.mixer(gain(x.bass.strip));
    assert!(before == x.depends());
    x.s.mixer(gain(x.kick.strip));
    assert!(before != x.depends());
}

#[test]
fn a_regions_name_is_not_heard() {
    let (mut s, vox, path) = Song::new();
    let bass = s.track("Bass");
    s.key(bass.strip, path);
    let region = s.audio(vox, 8);
    let parts = s.plan(&[vox, bass.lane]).parts;
    let before = s.depends(&parts);
    let name = Some("Verse".into());
    s.run(Command::Region(RegionCmd::SetName { region, name }));
    assert!(before == s.depends(&parts));
}

/// The bass ends with beat 1 and its tail with beat 11, as the render does
/// but for two seconds more.
#[test]
fn what_comes_after_the_tail_is_not_heard() {
    let kick = |beat| move |x: &mut Ducked| x.s.notes(x.kick.lane, vec![note(beat, 1)]);
    assert!(!same(kick(10)));
    assert!(same(kick(16)));
    assert!(same(kick(200)));
    // A key that plays on to the song's end does so past the tail too.
    let mut x = short();
    x.s.effects(x.kick.lane, vec![arp(true)]);
    let before = x.depends();
    x.s.notes(x.other.lane, vec![note(5, 1)]);
    assert!(before != x.depends(), "it plays on for longer");
    x.s.notes(x.other.lane, vec![note(20, 1)]);
    let before = x.depends();
    x.s.notes(x.other.lane, vec![note(200, 1)]);
    assert!(before == x.depends());
}

/// The render stops with the song, and so does a key's loop: when the song
/// ends inside the tail, a note anywhere that makes it longer is heard.
#[test]
fn a_song_that_ends_later_inside_the_tail_is_heard() {
    let longer = |mut x: Ducked| {
        x.s.looper(x.kick.strip);
        let before = x.depends();
        x.s.notes(x.other.lane, vec![note(5, 1)]);
        before != x.depends()
    };
    assert!(longer(short()));
    assert!(!longer(ducked()));
}

/// A control moves towards its next point, wherever that is.
#[test]
fn the_first_move_after_the_tail_is_heard() {
    let mut x = ducked();
    let point = |x: &mut Ducked, beat: i64| {
        let target = AutomationTarget::StripFader(x.kick.strip);
        let body = EventBody::automation(target, fader_norm(-6.0));
        x.s.notes(x.other.lane, vec![EventSpec::new(Tick(beat * Q), body)]);
    };
    let before = x.depends();
    point(&mut x, 200);
    assert!(before != x.depends());
    let before = x.depends();
    point(&mut x, 300);
    assert!(before == x.depends());
    point(&mut x, 100);
    assert!(before != x.depends());
}

#[test]
fn what_was_missing_and_came_back_is_heard() {
    let (mut s, vox, path) = Song::new();
    let bass = s.track("Bass");
    let slot = s.key(bass.strip, path);
    let parts = s.plan(&[bass.lane]).parts;
    let of = |slots: &[PluginInstanceId], media: &[MediaId]| {
        let gone = Gone {
            slots: &slots.iter().copied().collect(),
            media: &media
                .iter()
                .map(|m| (*m, OfflineReasonRow::Missing))
                .collect(),
        };
        depends(s.doc(), s.seq, &parts, 48_000, TAIL, &gone)
    };
    let file = *s.doc().media().keys().next().unwrap();
    let whole = of(&[], &[]);
    assert!(whole == of(&[], &[]));
    assert!(whole != of(&[slot], &[]));
    assert!(whole != of(&[], &[file]));
    assert!(of(&[slot], &[]) == of(&[slot], &[]));
    // What the bass is not heard through does not matter.
    let other = (PluginInstanceId(999), MediaId(999));
    assert!(whole == of(&[other.0], &[other.1]));
    assert_eq!(s.doc().lane(s.seq, vox).unwrap().name, "Vox");
}

/// A bypassed looper is silent in the song too.
#[test]
fn a_bypassed_looper_cuts_nothing() {
    let (mut s, _, _) = Song::new();
    let kick = s.track("Kick");
    let bass = s.track("Bass");
    s.key(bass.strip, kick.strip);
    let slot = s.looper(kick.strip);
    let both = [kick.lane, bass.lane];
    assert_eq!(s.plan(&both).passes.len(), 2);
    s.mixer(MixerCmd::SetBypass { slot, bypass: true });
    assert_eq!(taken_by(&s.plan(&both)), [[kick.strip, bass.strip]]);
}

/// A reference on a track with a latched arpeggio, whose notes play another
/// instrument and never go through it.
#[test]
fn a_reference_past_a_latched_effect_can_be_bounced() {
    let (mut s, _, _) = Song::new();
    let pad = s.track("Pad");
    let bass = s.track("Bass");
    let mut use_of = |dest| {
        let (sub, lane) = s.b.sequence("Sub", "In", Some(dest)).unwrap();
        s.run(Command::Event(core_model::command::EventCmd::Insert {
            seq: sub,
            lane,
            events: vec![note(0, 1)],
        }));
        s.b.reference(s.seq, pad.lane, 4 * Q, sub, 1, 0).unwrap()
    };
    let past = use_of(bass.dest);
    let through = use_of(pad.dest);
    s.notes(bass.lane, vec![note(30, 1)]);
    s.effects(pad.lane, vec![arp(true)]);
    let p = s.plan_regions(&[past]);
    assert_eq!(taken_by(&p), [[bass.strip]]);
    let ask = s.ask(&[], &[through]);
    let refused = plan(s.doc(), &ask, &nothing(), TAIL).err().unwrap();
    assert!(refused.to_string().contains("play on between regions"));
}

/// Then the other parts are still the same.
#[test]
fn a_track_that_is_gone_changes_only_its_own_part() {
    let mut x = ducked();
    // The song ends no earlier without the track.
    x.s.notes(x.kick.lane, vec![note(50, 1)]);
    x.parts = x.s.plan(&[x.bass.lane, x.other.lane]).parts;
    let before = x.depends();
    let (seq, lane) = (x.s.seq, x.other.lane);
    x.s.run(Command::Lane(LaneCmd::Remove { seq, lane }));
    let now = x.depends();
    assert_eq!(now.parts.len(), 2);
    assert!(before.parts[0] == now.parts[0]);
    assert!(before.parts[1] != now.parts[1]);
}

/// Bass, ducked by the bus Key, which gets Loop 1 of the looper on Other.
fn ducked_by_a_loop() -> (Ducked, PluginInstanceId, Output) {
    let mut x = ducked();
    let key = Output::Bus(x.s.doc().plugin_slot(x.slot).unwrap().sidechain.unwrap());
    let looper = x.s.looper(x.other.strip);
    x.s.layer(looper, 1);
    x.s.route(looper, 0, Some(key));
    (x, looper, key)
}

#[test]
fn a_loop_that_goes_to_a_key_is_heard() {
    type Edit = fn(&mut Ducked, PluginInstanceId);
    let same = |edit: Edit| {
        let (mut x, looper, _) = ducked_by_a_loop();
        let before = x.depends();
        edit(&mut x, looper);
        before == x.depends()
    };
    let changes: [(&str, Edit); 8] = [
        ("its output", |x, l| x.s.route(l, 0, None)),
        ("the other loop comes too", |x, l| {
            let key = x.s.doc().plugin_slot(x.slot).unwrap().sidechain;
            x.s.route(l, 1, key.map(Output::Bus));
        }),
        ("its level", |x, slot| {
            let (loop_, change) = (0, LoopChange::Level(-6.0));
            let cmd = LooperCmd::Set {
                slot,
                loop_,
                change,
            };
            x.s.run(Command::Looper(cmd));
        }),
        ("a clear", |x, slot| {
            let loops = [true, false];
            x.s.run(Command::Looper(LooperCmd::Clear { slot, loops }));
        }),
        ("a bypass", |x, slot| {
            x.s.mixer(MixerCmd::SetBypass { slot, bypass: true });
        }),
        ("its channel's mute", |x, _| {
            let (strip, mute) = (x.other.strip, true);
            x.s.mixer(MixerCmd::SetMute { strip, mute });
        }),
        ("a mute that is drawn there", |x, _| {
            let mute = move_at(AutomationTarget::StripMute(x.other.strip));
            x.s.notes(x.kick.lane, mute);
        }),
        ("a VCA's mute", |x, _| {
            let (vca, mute) = (x.s.vca(x.other.strip), true);
            x.s.run(Command::Groups(GroupCmd::SetVcaMute { vca, mute }));
        }),
    ];
    for (what, edit) in changes {
        assert!(!same(edit), "{what}");
    }
    // Nothing else of its channel reaches the bass.
    let others: [(&str, Edit); 5] = [
        ("nothing", |_, _| {}),
        ("its channel's fader", |x, _| {
            x.s.mixer(gain(x.other.strip));
        }),
        ("a note there", |x, _| {
            x.s.notes(x.other.lane, vec![note(2, 1)]);
        }),
        ("a plug-in there", |x, _| {
            x.s.b.insert(x.other.strip, plugin("Echo")).unwrap();
        }),
        ("a VCA's fader", |x, _| {
            let (vca, gain_db) = (x.s.vca(x.other.strip), -6.0);
            x.s.run(Command::Groups(GroupCmd::SetVcaLevel { vca, gain_db }));
        }),
    ];
    for (what, edit) in others {
        assert!(same(edit), "{what}");
    }
    // The user is told whose loop it is.
    let (x, looper, _) = ducked_by_a_loop();
    assert_eq!(
        told(x, |x| x.s.route(looper, 0, None)),
        "Other, which Bass listens to, changed while Bass was being bounced, \
         so nothing was added."
    );
}

/// A key's loop with an output of its own is not in what the bass hears.
#[test]
fn a_keys_loop_that_goes_elsewhere_is_not_heard() {
    let mut x = ducked();
    let looper = x.s.looper(x.kick.strip);
    let here = x.depends();
    x.s.route(looper, 0, Some(Output::Master));
    let away = x.depends();
    assert!(here != away);
    x.s.run(Command::Looper(LooperCmd::Set {
        slot: looper,
        loop_: 0,
        change: LoopChange::Level(-6.0),
    }));
    assert!(away == x.depends());
}

#[test]
fn a_loop_that_goes_to_a_key_and_is_missing_is_asked_about() {
    let (mut x, looper, key) = ducked_by_a_loop();
    let set = x.s.doc().plugin_slot(looper).unwrap().looper.clone();
    let [one, two] = [0, 1].map(|i| set.as_ref().unwrap().loops[i].layers[0].media);
    let asked = |x: &Ducked, media: MediaId| {
        let gone = Gone {
            slots: &BTreeSet::new(),
            media: &[(media, OfflineReasonRow::Missing)].into(),
        };
        let ask = x.s.ask(&[x.bass.lane], &[]);
        check(x.s.doc(), &ask, &gone, TAIL).unwrap().question
    };
    let question = |name| Some(format!("{name} is missing. Bounce Bass without it?"));
    assert_eq!(asked(&x, one), question("Loop 1"));
    assert_eq!(asked(&x, two), None, "it stays on its channel");
    x.s.route(looper, 0, None);
    x.s.route(looper, 1, Some(key));
    assert_eq!(asked(&x, one), None);
    assert_eq!(asked(&x, two), question("Loop 2"));
}

/// The kick's own file is without its loops, but the bass hears the one that
/// goes to its key, in the same pass.
#[test]
fn a_loop_that_goes_to_a_key_stays_in_the_pass() {
    let (mut s, _, _) = Song::new();
    let kick = s.track("Kick");
    let bass = s.track("Bass");
    let bus = s.b.bus("Key").unwrap();
    s.key(bass.strip, bus);
    let looper = s.looper(kick.strip);
    s.layer(looper, 1);
    s.route(looper, 0, Some(Output::Bus(bus)));
    let both = [kick.lane, bass.lane];
    let stay = |s: &Song| {
        let p = s.plan(&both);
        assert_eq!(taken_by(&p), [[kick.strip, bass.strip]]);
        let set = p.passes[0].doc.plugin_slot(looper).unwrap().looper.clone();
        set.unwrap().loops.each_ref().map(|l| !l.layers.is_empty())
    };
    assert_eq!(stay(&s), [true, false]);
    // When they take turns, Loop 2 is silent while Loop 1 is on. It must not
    // start for want of it.
    s.route(looper, 0, None);
    s.route(looper, 1, Some(Output::Bus(bus)));
    assert_eq!(stay(&s), [false, true]);
    s.run(Command::Looper(LooperCmd::SetOptions {
        slot: looper,
        take_turns: true,
        stop_at: core_model::looper::LoopStopAt::LoopEnd,
        with_song: true,
    }));
    assert_eq!(stay(&s), [false, false]);
}
