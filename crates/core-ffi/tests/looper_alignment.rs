//! A loop lands where it was played (looper plan Task 12), whatever the
//! delay of the device and of the plug-ins.
//!
//! The device is simulated: block by block, with an input that comes in
//! [`Case::delay`] frames after it was sung, and keys that are played
//! [`Case::output`] frames of the output before their block is. First the song
//! alone tells where its beats are heard. Then somebody sings, or plays, a
//! click on each heard beat, and records that.
//!
//! The last tests are of the session: what it takes a press to record, and
//! that all of it comes together.

mod common;

use core_dsp::looper::{CHUNK_FRAMES, LoopId, LoopSource, LoopState, Press};
use core_engine::backend::{BlockTime, InputBlock};
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::Builder;
use core_engine::graph::{EffectNode, InsertFactory, TestInserts};
use core_engine::input::{InputSpec, MidiIn, MidiInputSpec, MonitorRoute, port_key};
use core_engine::midi1::Midi1Msg;
use core_engine::offline::{FakeInput, OfflineSinks};
use core_engine::render::Renderer;
use core_host::PluginHost;
use core_host::builtin::looper::{LOOPER_ID, LoopStore, StoreEvent, looper_ref};
use core_host::shelf::ShelfFactory;
use core_media::caf::{CafWriter, WriteMode};
use core_media::loops::read_layer;
use core_media::stream::{DiskMode, MediaFile};
use core_model::automation::AutomationTarget;
use core_model::command::groups::GroupCmd;
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::command::{Command, LaneCmd, MixerCmd, RoutingCmd, SettingsCmd};
use core_model::document::Document;
use core_model::event::{EventBody, Fade};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{AnyId, LaneId, OutputPathId, PluginInstanceId, SeqId, StripId};
use core_model::lane::{FxActsOn, InputChannels, LaneInput, MonitorMode};
use core_model::looper::{LoopSet, LoopUnit};
use core_model::mixer::{AuxSend, GAIN_FLOOR_DB, Output, PluginSlot, StripKind, Swatch};
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::audio::set_software_monitoring;
use vizdaw_ffi::edit::{FxActsOnRow, MonitorModeRow};
use vizdaw_ffi::host::{
    debug_fake_device, debug_hold_offline, debug_offline_tone, force_offline, reset_host,
    set_fake_input,
};
use vizdaw_ffi::input_fx::{InputFxKindRow, InputFxRow};
use vizdaw_ffi::record::set_record_latency_trim;
use vizdaw_ffi::{EditCommand, LaneEdit, Session};

use Src::{Keys, Mic, Track};

const SR: f64 = 48_000.0;
const BEAT: usize = 24_000;
const BAR: usize = 4 * BEAT;
const BLOCK: usize = 64;
/// Where Play is pressed.
const PLAY: usize = 20 * BLOCK;

/// The looper is hosted as in the app, the rest are test plug-ins.
struct Both(ShelfFactory, TestInserts);

impl InsertFactory for Both {
    fn make(&mut self, s: &PluginSlot, r: f64, n: u32) -> Result<Box<dyn EffectNode>, String> {
        if s.plugin.id == LOOPER_ID {
            self.0.make(s, r, n)
        } else {
            self.1.make(s, r, n)
        }
    }
}

/// Who makes the clicks that are recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Src {
    /// A track of the song.
    Track,
    /// A singer on the beats that are heard.
    Mic,
    /// Somebody who plays the synth on them.
    Keys,
}

impl Src {
    fn source(self) -> LoopSource {
        match self {
            Track => LoopSource::Playback,
            Mic => LoopSource::LiveAudio,
            Keys => LoopSource::LiveInstrument,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Case {
    src: Src,
    /// The latency of a plug-in before the looper, on the source's strip.
    before: u32,
    /// That of one on a strip that has no part in this.
    elsewhere: u32,
    /// The looper is on a bus that the source's strip goes to.
    bus: bool,
    /// Both loops go to another bus, which has a plug-in with a latency of
    /// 512 frames.
    routed: bool,
    /// The track goes to that bus as well.
    mixed: bool,
    /// How late the input comes in.
    delay: usize,
    /// How long before a block is heard it is rendered.
    output: usize,
    unit: LoopUnit,
    /// Its length, 0 for one that a second press ends.
    count: u16,
    /// The beat of the first click. The recording is from its bar line on.
    first: usize,
}

impl Case {
    fn new(src: Src) -> Case {
        Case {
            src,
            before: 0,
            elsewhere: 0,
            bus: false,
            mixed: false,
            routed: false,
            delay: 700,
            output: 0,
            unit: LoopUnit::Bars,
            count: 0,
            first: 4,
        }
    }
}

/// The song: a track with clicks on some beats, a synth, and two inputs, each on a
/// strip of its own.
struct Song {
    b: Builder,
    seq: SeqId,
    path: [OutputPathId; 2],
    inputs: InputSpec,
    media: MediaFile,
    /// Those of the track, the first input, the synth and the second input.
    strips: [StripId; 4],
    dir: tempfile::TempDir,
}

fn output(b: &mut Builder, seq: SeqId, lane: LaneId, name: &str) -> OutputPathId {
    let add = RoutingCmd::AddOutput {
        name: name.into(),
        reference: "audio:1-2".into(),
    };
    let made = b.run(Command::Routing(add)).unwrap();
    let path = made.created.iter().find_map(|i| match i {
        AnyId::Output(o) => Some(*o),
        _ => None,
    });
    b.run(Command::Lane(LaneCmd::SetOutput {
        seq,
        lane,
        output: path,
    }))
    .unwrap();
    path.unwrap()
}

impl Song {
    fn new(clicks: Range<usize>) -> Song {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Builder::new();
        b.run(Command::Settings(SettingsCmd::SetFormat {
            format: AudioFormat {
                sample_rate: 48_000,
                depth: BitDepth::Float32,
            },
            swaps: Vec::new(),
        }))
        .unwrap();
        let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
        let (seq, track) = b.sequence("S", "Track", None).unwrap();
        let frames = 24 * BEAT;
        let id = b.media("Media/clicks.caf", frames as u64, 2).unwrap();
        let mut pcm = vec![[0.0f32; 2]; frames];
        for beat in clicks {
            pcm[beat * BEAT] = [0.5; 2];
        }
        let path = dir.path().join("clicks.caf");
        let (depth, mode) = (BitDepth::Float32, WriteMode::Normal);
        let mut w = CafWriter::create(&path, 48_000, 2, depth, mode).unwrap();
        w.write(pcm.as_flattened()).unwrap();
        w.finish().unwrap();
        let none = Fade::default();
        b.region(seq, track, 0, id, 0, frames as u64, 0.0, none, none)
            .unwrap();
        let keys = b.lane(seq, "Keys", Some(synth)).unwrap();
        let mics = ["Mic", "Other mic"].map(|n| b.lane(seq, n, None).unwrap());
        let paths = mics.map(|lane| output(&mut b, seq, lane, &format!("Out {}", lane.0)));
        let track_path = b.doc().lane(seq, track).unwrap().audio_out.unwrap();
        let strip = |kind| b.strip_of(kind).unwrap();
        let strips = [
            strip(StripKind::AudioPath(track_path)),
            strip(StripKind::AudioPath(paths[0])),
            strip(StripKind::BuiltinSynth),
            strip(StripKind::AudioPath(paths[1])),
        ];
        let route = |i: usize| MonitorRoute {
            lane: mics[i],
            path: paths[i],
            left: i as u16,
            right: i as u16,
            mode: MonitorMode::Input,
            armed: false,
        };
        let inputs = InputSpec {
            midi: vec![MidiInputSpec {
                acts_on: FxActsOn::Input,
                lane: keys,
                port: Some(port_key("K")),
                channel: Some(0),
                dest: Some(synth),
                thru: true,
                armed: false,
                fx: vec![],
                mpe: None,
            }],
            monitor: vec![route(0), route(1)],
        };
        Song {
            b,
            seq,
            path: paths,
            inputs,
            media: MediaFile { id, path },
            strips,
            dir,
        }
    }

    fn of(c: Case) -> (Song, PluginInstanceId) {
        let mut song = Song::new(c.first..c.first + 4);
        let [track, mic, keys, _] = song.strips;
        let own = match c.src {
            Track => track,
            Mic => mic,
            Keys => keys,
        };
        let other = if c.src == Mic { keys } else { mic };
        song.latency(other, c.elsewhere);
        song.latency(own, c.before);
        let mut place = own;
        if c.bus {
            place = song.bus(&[own]);
            if c.mixed {
                song.to(track, place);
            }
        }
        let slot = song.b.insert(place, looper_ref()).unwrap();
        if c.routed {
            let out = song.b.bus("Out").unwrap();
            song.latency(out, 512);
            for loop_ in [0, 1] {
                let change = LoopChange::Output(Some(Output::Bus(out)));
                let cmd = LooperCmd::Set {
                    slot,
                    loop_,
                    change,
                };
                song.b.run(Command::Looper(cmd)).unwrap();
            }
        }
        (song, slot)
    }

    fn latency(&mut self, strip: StripId, frames: u32) {
        if frames > 0 {
            let plugin = TestInserts::plugin(&format!("gain=1,latency={frames}"));
            self.b.insert(strip, plugin).unwrap();
        }
    }

    fn bus(&mut self, from: &[StripId]) -> StripId {
        let bus = self.b.bus("Bus").unwrap();
        from.iter().for_each(|s| self.to(*s, bus));
        bus
    }

    fn to(&mut self, strip: StripId, bus: StripId) {
        let output = Output::Bus(bus);
        let to = MixerCmd::SetOutput { strip, output };
        self.b.mixer(to).unwrap();
    }

    fn doc(&self) -> Document {
        self.b.doc().clone()
    }
}

struct Rig {
    engine: Engine,
    renderer: Renderer,
    host: PluginHost,
    store: Arc<LoopStore>,
    seq: SeqId,
    run: usize,
    delay: usize,
    output: usize,
    /// What the device gave out.
    out: Vec<f32>,
    /// The clicks that come in, each with its input and run frame.
    sung: Vec<(usize, usize)>,
    /// When a key goes down, by the block that is rendered then.
    keys: Vec<usize>,
    /// The layers, in the order in which they came, by token.
    layers: Vec<(u32, Vec<f32>, Option<u64>)>,
    _dir: tempfile::TempDir,
}

fn ns(run: usize) -> u64 {
    5_000_000_000 + (run as f64 / SR * 1e9).round() as u64
}

impl Rig {
    /// The song plays from [`PLAY`] on.
    fn new(song: Song, slot: PluginInstanceId, c: Case) -> Rig {
        let doc = song.doc();
        let mut host = PluginHost::new(SR, BLOCK as u32).unwrap();
        host.sync(&doc);
        host.wait_ready(Duration::from_secs(30));
        let mut cfg = EngineConfig::new(SR);
        cfg.max_frames = BLOCK as u32;
        cfg.disk = DiskMode::Manual;
        let sinks = Box::new(OfflineSinks::new(1 << 16).with_tone());
        let (mut engine, renderer) = Engine::new(cfg, sinks).unwrap();
        engine.set_insert_factory(Box::new(Both(host.factory(), TestInserts::new())));
        engine.set_media(vec![song.media]);
        engine.set_inputs(song.inputs);
        engine.set_output_delay(c.output as u32);
        engine.load(&doc, song.seq).unwrap();
        engine.set_loop(false).unwrap();
        let store = host.looper(slot).unwrap();
        let mut set = LoopSet::new(song.seq);
        for l in &mut set.loops {
            (l.unit, l.count) = (c.unit, c.count);
        }
        store.show(&set, &|_| None);
        let mut rig = Rig {
            engine,
            renderer,
            host,
            store,
            seq: song.seq,
            run: 0,
            delay: c.delay,
            output: c.output,
            out: Vec::new(),
            sung: Vec::new(),
            keys: Vec::new(),
            layers: Vec::new(),
            _dir: song.dir,
        };
        rig.to(PLAY);
        rig.engine.play().unwrap();
        rig
    }

    /// Where the song's four clicks are heard, without anybody else.
    fn heard(c: Case) -> Vec<usize> {
        let (song, slot) = Song::of(c);
        let mut rig = Rig::new(song, slot, c);
        rig.to(PLAY + (c.first + 4) * BEAT);
        let heard = onsets(&rig.out, 0);
        assert_eq!(heard.len(), 4, "{c:?}: {heard:?}");
        heard
    }

    /// What `who` plays at `at`, as it is heard.
    fn play(&mut self, who: Src, at: &[usize]) {
        match who {
            Track => {}
            Mic => self.sung.extend(at.iter().map(|at| (0, at + self.delay))),
            Keys => self.keys.extend(at.iter().map(|at| at + self.output)),
        }
    }

    /// Presses Loop 1 as somebody hears frame `at` of the output.
    fn press(&mut self, source: LoopSource, at: usize) {
        self.to(at + self.output);
        let press = Press::Loop(LoopId::One);
        assert!(self.store.press_for(press, ns(at), source));
    }

    fn to(&mut self, end: usize) {
        while self.run < end {
            self.engine.streamer().service();
            let mut input = [[0.0f32; BLOCK]; 2];
            for (ch, at) in &self.sung {
                if (self.run..self.run + BLOCK).contains(at) {
                    input[*ch][at - self.run] = 0.5;
                }
            }
            for at in self.keys.clone() {
                // It comes with the next block, wherever it falls.
                assert_eq!(at % BLOCK, 0, "not at a block's start");
                if at == self.run {
                    self.key(Midi1Msg::three(0x90, 60, 100));
                } else if at + 38 * BLOCK == self.run {
                    self.key(Midi1Msg::three(0x80, 60, 0));
                }
            }
            let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
            let [one, two] = &input;
            let time = BlockTime {
                host_time_ns: ns(self.run),
                sample_rate: SR,
            };
            let input = InputBlock {
                channels: &[one, two],
                delay_frames: self.delay as i64,
            };
            let out = &mut [&mut l[..], &mut r[..]];
            self.renderer.process_input(out, BLOCK as u32, time, input);
            self.out.extend_from_slice(&l);
            self.run += BLOCK;
            self.collect();
            // The store's thread brings the memory.
            std::thread::sleep(Duration::from_micros(20));
        }
    }

    fn collect(&mut self) {
        for c in self.store.chunks() {
            let i = self.layers.iter().position(|l| l.0 == c.token);
            let i = i.unwrap_or_else(|| {
                self.layers.push((c.token, Vec::new(), None));
                self.layers.len() - 1
            });
            let layer = &mut self.layers[i].1;
            let at = c.index as usize * CHUNK_FRAMES;
            layer.resize(layer.len().max(at + CHUNK_FRAMES), 0.0);
            layer[at..at + CHUNK_FRAMES].copy_from_slice(&c.chunk.left[..CHUNK_FRAMES]);
        }
        for e in self.store.events() {
            if let StoreEvent::LayerDone { token, frames, .. } = e {
                let layer = self.layers.iter_mut().find(|l| l.0 == token).unwrap();
                layer.1.resize(frames as usize, 0.0);
                layer.2 = Some(frames);
            }
        }
    }

    fn key(&self, msg: Midi1Msg) {
        assert!(self.engine.midi_sender().send(MidiIn {
            port: port_key("K").into(),
            host_ns: 0,
            msg
        }));
    }

    /// The clicks in layer `i`, which is finished.
    fn clicks(&self, i: usize) -> Vec<usize> {
        let (_, layer, frames) = &self.layers[i];
        assert!(frames.is_some(), "layer {i} is not finished");
        onsets(layer, 0)
    }

    /// Another plug-in latency while everything runs.
    fn load(&mut self, doc: &Document) {
        self.host.sync(doc);
        self.engine.load(doc, self.seq).unwrap();
    }
}

/// Where a sound begins after 1000 frames of silence.
fn onsets(x: &[f32], from: usize) -> Vec<usize> {
    let (mut quiet, mut v) = (1_000, vec![]);
    for (i, s) in x.iter().enumerate().skip(from) {
        if s.abs() <= 1e-5 {
            quiet += 1;
            continue;
        }
        if quiet >= 1_000 {
            v.push(i);
        }
        quiet = 0;
    }
    v
}

/// How far each of `at` is from its beat, counted from `zero`.
fn off(at: &[usize], zero: usize) -> Vec<i64> {
    let beat = BEAT as i64;
    let off = |at: &usize| (*at as i64 - zero as i64 + beat / 2).rem_euclid(beat) - beat / 2;
    at.iter().map(off).collect()
}

#[track_caller]
fn on_the_beat(at: &[usize], zero: usize, count: usize, what: &str) {
    let off = off(at, zero);
    assert_eq!(off.len(), count, "{what}: {at:?}");
    assert!(off.iter().all(|o| o.abs() <= 1), "{what}: off by {off:?}");
}

/// Records a bar of clicks; the clicks in the layer and those that are heard
/// after it are on the beat that was heard.
#[track_caller]
fn lands(c: Case) -> Rig {
    let what = format!("{c:?}");
    let heard = Rig::heard(c);
    // Its bar line may have no click.
    let without = c.first % 4;
    let zero = heard[0] - without * BEAT;
    let (song, slot) = Song::of(c);
    let mut rig = Rig::new(song, slot, c);
    rig.play(c.src, &heard[..4 - without]);
    rig.press(c.src.source(), zero);
    if c.count == 0 {
        rig.press(c.src.source(), zero + BAR);
    }
    // Until nobody sings any more, or is heard to.
    let sings = (c.delay + BEAT / 2) / BEAT * BEAT;
    rig.to(zero + 2 * BAR + BEAT / 2 + sings);
    let view = rig.store.view().loops[0];
    let is = (view.state, view.frames as usize);
    assert_eq!(is, (LoopState::Playing, BAR), "{what}");
    on_the_beat(
        &rig.clicks(0),
        0,
        4 - without,
        &format!("{what}: the layer"),
    );
    let mut again = onsets(&rig.out, zero + BAR - BEAT / 2 + sings);
    if c.src == Keys && c.count == 0 {
        // A press on a beat that is heard comes after that beat was played
        // here: what the loop has in between is not heard this once.
        let late = off(&again[..1], zero)[0];
        let most = (rig.renderer.latency() as usize + c.output) as i64;
        assert!((0..=most).contains(&late), "{what}: {late}");
        again.remove(0);
        let count = if without > 0 { 3 } else { 4 };
        on_the_beat(&again, zero, count, &format!("{what}: the loop"));
        return rig;
    }
    // With a plug-in after the looper, here on the loops' bus, a beat is heard
    // after it has left the looper. So a press on it comes too late for the
    // loop's first click, routed or not.
    let missed = c.routed && c.count == 0;
    let count = if without > 0 || missed { 4 } else { 5 };
    on_the_beat(&again, zero, count, &format!("{what}: the loop"));
    rig
}

/// The places a plug-in with a latency of 512 frames, and the looper, can be.
fn places(src: Src) -> impl Iterator<Item = Case> {
    let x = 512;
    let all = [
        (0, 0, false),
        (0, x, false),
        (x, 0, false),
        (x, x, false),
        (x, 0, true),
        (0, x, true),
    ];
    all.into_iter().map(move |(before, elsewhere, bus)| Case {
        before,
        elsewhere,
        bus,
        ..Case::new(src)
    })
}

/// Ended by a press, and by its length.
fn both_ways(src: Src) {
    for c in places(src) {
        lands(c);
        lands(Case { count: 1, ..c });
    }
}

#[test]
fn a_track_that_is_looped_lands_on_the_beat() {
    both_ways(Track);
}

#[test]
fn a_singer_lands_on_the_beat() {
    both_ways(Mic);
}

#[test]
fn a_synth_that_is_played_lands_on_the_beat() {
    both_ways(Keys);
}

#[test]
fn a_loop_with_an_output_of_its_own_is_recorded_on_the_beat() {
    for src in [Track, Mic, Keys] {
        for before in [0, 512] {
            let c = Case {
                before,
                routed: true,
                ..Case::new(src)
            };
            lands(c);
            lands(Case { count: 1, ..c });
        }
    }
}

#[test]
fn a_key_played_to_a_device_that_is_heard_late_lands_on_the_beat() {
    // A plug-in moves the heard beats so that the key falls on a block.
    for (before, elsewhere, bus) in [(532, 0, false), (0, 532, false), (532, 0, true)] {
        let c = Case {
            before,
            elsewhere,
            bus,
            output: 300,
            ..Case::new(Keys)
        };
        assert_eq!((Rig::heard(c)[0] + 300) % BLOCK, 0);
        lands(c);
        lands(Case { count: 1, ..c });
    }
}

#[test]
fn a_loop_from_the_start_of_the_song_lands_on_its_bar() {
    // The song comes by the looper after it began: the first bar line is not
    // the one that lies before that.
    for src in [Track, Mic, Keys] {
        lands(Case {
            before: 512,
            first: 1,
            ..Case::new(src)
        });
    }
}

#[test]
fn a_bus_with_live_and_played_sound_is_placed_for_the_input() {
    let c = Case {
        bus: true,
        mixed: true,
        before: 512,
        ..Case::new(Mic)
    };
    let zero = Rig::heard(c)[0];
    let (song, slot) = Song::of(c);
    let mut rig = Rig::new(song, slot, c);
    // Between the clicks of the track.
    let sung = [0, 1, 2, 3].map(|i| zero + i * BEAT + BEAT / 2);
    rig.play(Mic, &sung);
    rig.press(LoopSource::LiveAudio, zero);
    rig.press(LoopSource::LiveAudio, zero + BAR);
    rig.to(zero + 2 * BAR);
    let clicks = rig.clicks(0);
    let live = |at: &&usize| off(&[**at], BEAT / 2)[0].abs() < 2_000;
    let (live, track): (Vec<usize>, Vec<usize>) = clicks.iter().partition(|at| live(at));
    on_the_beat(&live, BEAT / 2, 4, "sung");
    // The track, which is on time, is read as late as the singer: that is why
    // the row says to put the looper on the input's own strip.
    let early = off(&track, 0);
    assert!(
        early.iter().all(|o| (o + 700 + 512).abs() <= 1),
        "{early:?}"
    );
}

#[test]
fn of_two_inputs_on_a_bus_the_first_in_the_graph_lands_on_the_beat() {
    for latent in [0, 1] {
        let c = Case::new(Mic);
        let make = || {
            let mut song = Song::new(4..8);
            let mics = [song.strips[1], song.strips[3]];
            song.latency(mics[latent], 512);
            let bus = song.bus(&mics);
            let slot = song.b.insert(bus, looper_ref()).unwrap();
            assert!(song.path[0] < song.path[1]);
            (song, slot)
        };
        let (song, slot) = make();
        let mut rig = Rig::new(song, slot, c);
        rig.to(PLAY + 8 * BEAT);
        let zero = onsets(&rig.out, 0)[0];
        // Each alone, and what its strip's lead is off the other's.
        for (ch, by) in [(0, 0), (1, if latent == 0 { -512 } else { 512 })] {
            let (song, slot) = make();
            let mut rig = Rig::new(song, slot, c);
            rig.sung = (0..4).map(|i| (ch, zero + i * BEAT + 700)).collect();
            // Room for one that is early.
            rig.sung.iter_mut().for_each(|s| s.1 += BEAT / 2);
            rig.press(LoopSource::LiveAudio, zero);
            rig.press(LoopSource::LiveAudio, zero + BAR);
            rig.to(zero + 2 * BAR);
            let off = off(&rig.clicks(0), BEAT / 2);
            assert_eq!(off.len(), 4);
            let is = off.iter().all(|o| (o - by).abs() <= 1);
            assert!(is, "latent {latent}, input {ch}: {off:?}, not {by}");
        }
    }
}

#[test]
fn a_free_loop_has_what_was_played_in_its_first_frames() {
    for src in [Track, Mic, Keys] {
        for (before, elsewhere) in [(0, 0), (512, 0), (0, 512)] {
            let c = Case {
                before,
                elsewhere,
                unit: LoopUnit::Free,
                ..Case::new(src)
            };
            let heard = Rig::heard(c);
            let (song, slot) = Song::of(c);
            let mut rig = Rig::new(song, slot, c);
            rig.play(src, &heard);
            // 10 frames before the first click that is heard.
            let from = heard[0] - 10;
            rig.press(src.source(), from);
            rig.press(src.source(), from + 2 * BEAT + 5_000);
            rig.to(from + 3 * BAR);
            let what = format!("{c:?}");
            assert_eq!(rig.layers[0].2, Some(2 * BEAT as u64 + 5_000), "{what}");
            on_the_beat(&rig.clicks(0), 10, 3, &what);
        }
    }
}

#[test]
fn an_overdub_lands_on_the_beat() {
    for src in [Mic, Keys] {
        for (before, elsewhere) in [(0, 0), (512, 0), (0, 512)] {
            let c = Case {
                before,
                elsewhere,
                ..Case::new(src)
            };
            let mut rig = lands(c);
            let zero = Rig::heard(c)[0];
            // Between the clicks that are there. 24 000 / 2 is no whole
            // number of blocks, so 188 of them.
            let by = 188 * BLOCK;
            let from = zero + 3 * BAR;
            rig.play(src, &[0, 1, 2, 3].map(|i| from + i * BEAT + by));
            rig.press(src.source(), from);
            rig.press(src.source(), from + BAR);
            rig.to(from + 2 * BAR);
            let what = format!("{c:?}: the overdub");
            let clicks = rig.clicks(1);
            on_the_beat(&clicks, by, 4, &what);
        }
    }
}

#[test]
fn a_press_with_a_late_input_still_finds_the_first_frames() {
    // 0.9 seconds, and a plug-in.
    lands(Case {
        delay: 43_200,
        elsewhere: 512,
        ..Case::new(Mic)
    });
}

#[test]
fn an_input_over_a_second_late_is_placed_for_a_second() {
    let c = Case {
        delay: 50_000,
        ..Case::new(Mic)
    };
    let heard = Rig::heard(c);
    let (song, slot) = Song::of(c);
    let mut rig = Rig::new(song, slot, c);
    rig.play(Mic, &heard);
    rig.press(LoopSource::LiveAudio, heard[0]);
    rig.press(LoopSource::LiveAudio, heard[0] + BAR);
    rig.to(heard[0] + 3 * BAR);
    let clicks = rig.clicks(0);
    assert_eq!(off(&clicks, 0), [2_000; 4], "{clicks:?}");
    assert!(rig.store.was_limited(), "for the log");
}

/// `c`'s song, and the same with another latency of its plug-in.
fn changed(c: Case, latency: u32) -> (Song, PluginInstanceId, Document) {
    let (mut song, slot) = Song::of(c);
    let was = song.b.doc().clone();
    let [track, mic, keys, _] = song.strips;
    let strip = match (c.elsewhere > 0, c.src) {
        (true, Mic) => keys,
        (true, _) => mic,
        (false, Track) => track,
        (false, Mic) => mic,
        (false, Keys) => keys,
    };
    let slot_was = was.mixer().strip(strip).unwrap().inserts[0].id;
    song.b
        .mixer(MixerCmd::RemoveInsert { slot: slot_was })
        .unwrap();
    let plugin = TestInserts::plugin(&format!("gain=1,latency={latency}"));
    let cmd = MixerCmd::AddInsert {
        strip,
        index: Some(0),
        plugin,
    };
    song.b.mixer(cmd).unwrap();
    let doc = song.doc();
    let (song, same) = Song::of(c);
    assert_eq!(slot, same);
    (song, slot, doc)
}

#[test]
fn a_loop_that_plays_stays_on_the_beat_when_the_latency_changes() {
    stays_on_the_beat(512, 1_024);
}

#[test]
fn a_loop_that_plays_stays_on_the_beat_when_the_latency_falls() {
    stays_on_the_beat(1_024, 512);
}

fn stays_on_the_beat(was: u32, is: u32) {
    for src in [Track, Mic, Keys] {
        for (before, elsewhere) in [(was, 0), (0, was)] {
            for unit in [LoopUnit::Bars, LoopUnit::Free] {
                let c = Case {
                    before,
                    elsewhere,
                    unit,
                    ..Case::new(src)
                };
                let heard = Rig::heard(c);
                let zero = heard[0];
                let (song, slot, other) = changed(c, is);
                let mut rig = Rig::new(song, slot, c);
                rig.play(src, &heard);
                rig.press(src.source(), zero);
                rig.press(src.source(), zero + BAR);
                rig.to(zero + BAR + 2 * BEAT + BEAT / 2);
                rig.load(&other);
                let from = rig.run;
                rig.to(from + BAR);
                // The song is heard so much later or earlier, and the loop with it.
                let again = onsets(&rig.out, from + 2_000);
                on_the_beat(
                    &again,
                    zero + is as usize - was as usize,
                    4,
                    &format!("{c:?}"),
                );
            }
        }
    }
}

#[test]
fn a_take_goes_on_when_the_latency_changes() {
    for src in [Track, Mic, Keys] {
        for (before, elsewhere) in [(512, 0), (0, 512)] {
            let c = Case {
                before,
                elsewhere,
                ..Case::new(src)
            };
            let what = format!("{c:?}");
            let heard = Rig::heard(c);
            let zero = heard[0];
            let (song, slot, slow) = changed(c, 1_024);
            let mut rig = Rig::new(song, slot, c);
            // Before the change, and to the beats as they are heard after it.
            rig.play(src, &[zero, heard[1], heard[2] + 512, heard[3] + 512]);
            rig.press(src.source(), zero);
            rig.to(zero + BEAT + BEAT / 2);
            rig.load(&slow);
            rig.press(src.source(), zero + BAR);
            rig.to(zero + 2 * BAR + BEAT);
            let view = rig.store.view().loops[0];
            assert_eq!(view.frames as usize, BAR, "{what}: cut");
            let off_by = off(&rig.clicks(0), 0);
            assert_eq!(off_by.len(), 4, "{what}: {off_by:?}");
            assert!(
                off_by[..2].iter().all(|o| o.abs() <= 1),
                "{what}: {off_by:?}"
            );
            // It keeps the place it began with. The song is heard later than
            // that, and what is played to it comes through the plug-in too.
            let twice = src != Track && before > 0;
            let by = if twice { 1_024 } else { 512 };
            let is = off_by[2..].iter().all(|o| (o - by).abs() <= 1);
            assert!(is, "{what}: {off_by:?}, not {by}");
            // And plays on the beat that is heard now.
            rig.to(zero + 3 * BAR);
            let round = onsets(&rig.out, zero + 2 * BAR - 1_000);
            on_the_beat(&round[..2], zero + 512, 2, &what);
        }
    }
}

// ---- The session ----

static SERIAL: Mutex<()> = Mutex::new(());

/// The offline device, whose input is what it gave out `late` frames before.
fn serial(late: u32) -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    debug_fake_device(None);
    debug_offline_tone(false);
    set_fake_input(Some(FakeInput::Loopback(late)));
    reset_host();
    g
}

/// An open song with a click on every beat, an input on a strip of its own
/// that is heard but not in the mix, a synth track, and a looper on each of
/// `on`.
struct App {
    s: Arc<Session>,
    slots: Vec<u64>,
    seq: u64,
    /// The track, the input and the synth's track.
    lanes: [u64; 3],
    /// The input's strip.
    mic: u64,
    dir: tempfile::TempDir,
}

/// Where a looper can be: the strip of the track, of the input, of the synth,
/// or a bus with all three.
#[derive(Clone, Copy)]
enum On {
    Strip(usize),
    Bus,
}

impl App {
    fn new(on: &[On], limiter: bool) -> App {
        App::with(on, limiter, |_| {})
    }

    /// `set` changes the song last.
    fn with(on: &[On], limiter: bool, set_up: impl FnOnce(&mut Song)) -> App {
        let mut song = Song::new(1..24);
        let seq = song.seq;
        let lanes: Vec<LaneId> = {
            let s = song.b.doc().sequence(seq).unwrap();
            s.lanes.iter().map(|l| l.id).collect()
        };
        let set = |b: &mut Builder, cmd| b.run(Command::Lane(cmd)).unwrap();
        let (keys, mic) = (lanes[1], lanes[2]);
        let input = LaneInput::Audio {
            channels: InputChannels::Mono(0),
            return_of: None,
        };
        for (lane, input) in [
            (mic, input),
            (
                keys,
                LaneInput::Midi {
                    port: None,
                    channel: None,
                },
            ),
        ] {
            let input = Some(input);
            set(&mut song.b, LaneCmd::SetInput { seq, lane, input });
        }
        let monitor = MonitorMode::Input;
        set(
            &mut song.b,
            LaneCmd::SetMonitor {
                seq,
                lane: mic,
                monitor,
            },
        );
        let strips = [song.strips[0], song.strips[1], song.strips[2]];
        // Else it would hear itself over and over.
        let strip = strips[1];
        song.b
            .mixer(MixerCmd::SetMute { strip, mute: true })
            .unwrap();
        if limiter {
            let limiter = core_host::builtin::builtin_ref("limiter").unwrap();
            song.b.insert(strip, limiter).unwrap();
        }
        let mut slots = Vec::new();
        for on in on {
            let strip = match on {
                On::Strip(i) => strips[*i],
                On::Bus => song.bus(&strips),
            };
            slots.push(song.b.insert(strip, looper_ref()).unwrap().0);
        }
        set_up(&mut song);
        let doc = song.doc();
        let pkg = song.dir.path().join("P.vizdaw");
        core_model::file::save(&doc, &pkg).unwrap();
        std::fs::create_dir_all(pkg.join("Media")).unwrap();
        let clicks = "Media/clicks.caf";
        std::fs::copy(song.dir.path().join("clicks.caf"), pkg.join(clicks)).unwrap();
        let s = Session::open(pkg.display().to_string()).unwrap();
        let trash = song.dir.path().join("Trash");
        s.debug_set_trash_dir(Some(trash.display().to_string()));
        App {
            s,
            slots,
            seq: seq.0,
            lanes: [lanes[0].0, mic.0, keys.0],
            mic: strips[1].0,
            dir: song.dir,
        }
    }

    /// The monitoring of the track, the input or the synth's track.
    fn monitor(&self, i: usize, monitor: MonitorModeRow) {
        let (seq, lane) = (self.seq, self.lanes[i]);
        let edit = LaneEdit::SetMonitor { seq, lane, monitor };
        self.s.edit(EditCommand::Lane { edit }, None).unwrap();
    }

    /// What a press on the first looper records, and what its row says.
    fn row(&self) -> (LoopSource, bool) {
        let own_strip = self.s.looper(self.slots[0]).unwrap().0.own_strip;
        (self.s.debug_loop_source(self.slots[0]), own_strip)
    }

    fn until(&self, what: &str, mut ok: impl FnMut(&App) -> bool) {
        let until = Instant::now() + common::wait_limit();
        while !ok(self) {
            self.s.idle().unwrap();
            assert!(Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait(&self, i: usize, want: LoopState) {
        let state = |x: &App| x.s.looper_now(x.slots[i]).unwrap().view.loops[0].state;
        self.until(&format!("{want:?}"), |x| state(x) == want);
    }

    /// Records a bar with each looper while the song plays, and gives how far the
    /// clicks in each layer are from their beat.
    fn record(&self) -> Vec<Vec<i64>> {
        let n = self.slots.len();
        let press = |i: usize| {
            let press = Press::Loop(LoopId::One);
            self.s.looper_press(self.slots[i], press, 0).unwrap();
        };
        self.one_bar();
        self.s.play(self.seq).unwrap();
        let start = Instant::now();
        self.until("the clicks", |_| start.elapsed().as_millis() > 1_000);
        (0..n).for_each(press);
        (0..n).for_each(|i| self.wait(i, LoopState::Playing));
        let layers = |x: &App, i: usize| {
            let set = x.s.looper_now(x.slots[i]).unwrap().set;
            set.loops[0].layers.iter().map(|l| l.media).next()
        };
        self.until("the layers", |x| (0..n).all(|i| layers(x, i).is_some()));
        self.s.stop().unwrap();
        self.s.save().unwrap();
        let offs = (0..n).map(|i| {
            let off = off(&onsets(&self.layer(i), 0), 0);
            assert_eq!(off.len(), 4, "looper {i}: {off:?}");
            off
        });
        offs.collect()
    }

    /// The first layer of looper `i`'s Loop 1, once the song is saved.
    fn layer(&self, i: usize) -> Vec<f32> {
        let set = self.s.looper_now(self.slots[i]).unwrap().set;
        let id = set.loops[0].layers[0].media.0;
        let media = self.s.media().unwrap();
        let path = &media.iter().find(|m| m.id == id).unwrap().path;
        read_layer(&self.dir.path().join("P.vizdaw").join(path))
            .unwrap()
            .left
    }

    /// Each looper's Loop 1 is to be one bar long.
    fn one_bar(&self) {
        for slot in &self.slots {
            let bar = LooperCmd::Set {
                slot: PluginInstanceId(*slot),
                loop_: 0,
                change: LoopChange::Length {
                    unit: LoopUnit::Bars,
                    count: 1,
                },
            };
            self.s.looper_edit(bar).unwrap();
        }
    }
}

#[test]
fn a_session_records_what_is_heard_on_the_beat() {
    for limiter in [false, true] {
        let _g = serial(700);
        let x = App::new(&[On::Strip(1), On::Strip(0)], limiter);
        let offs = x.record();
        for (what, off) in ["the input", "the track"].iter().zip(&offs) {
            assert!(off.iter().all(|o| o.abs() <= 1), "{what}: {off:?}");
        }
        x.s.close().unwrap();
    }
}

/// The user's trim of the input's delay counts for an input, once, and for
/// nothing else.
#[test]
fn the_trim_moves_only_an_input_and_once() {
    struct Untrim;
    impl Drop for Untrim {
        fn drop(&mut self) {
            set_record_latency_trim(0);
        }
    }
    let _g = serial(700);
    let _untrim = Untrim;
    set_record_latency_trim(100);
    let x = App::new(&[On::Strip(1), On::Strip(0)], false);
    let offs = x.record();
    assert!(offs[0].iter().all(|o| (o - 100).abs() <= 1), "{offs:?}");
    assert!(offs[1].iter().all(|o| o.abs() <= 1), "{offs:?}");
    x.s.close().unwrap();
}

#[test]
fn a_press_records_what_its_strip_has_at_that_moment() {
    let _g = serial(700);
    let all = [On::Strip(0), On::Strip(1), On::Strip(2)];
    let x = App::new(&all, false);
    let source = |i: usize| x.s.debug_loop_source(x.slots[i]);
    assert_eq!(source(0), LoopSource::Playback);
    assert_eq!(source(1), LoopSource::LiveAudio);
    // One that is not heard is not there.
    x.monitor(1, MonitorModeRow::Off);
    assert_eq!(source(1), LoopSource::Playback);
    x.monitor(1, MonitorModeRow::Input);
    set_software_monitoring(false);
    let off = source(1);
    set_software_monitoring(true);
    assert_eq!(off, LoopSource::Playback);
    assert_eq!(source(1), LoopSource::LiveAudio);
    // A synth that nobody plays, and one that somebody does.
    x.monitor(2, MonitorModeRow::Off);
    assert_eq!(source(2), LoopSource::Playback);
    x.monitor(2, MonitorModeRow::Input);
    assert_eq!(source(2), LoopSource::LiveInstrument);
    // Its track's mute silences what is played only where that goes through
    // what plays the track.
    let (seq, lane) = (x.seq, x.lanes[2]);
    x.s.set_lane_mute(seq, lane, true).unwrap();
    assert_eq!(source(2), LoopSource::LiveInstrument);
    let acts_on = FxActsOnRow::Playback;
    let edit = LaneEdit::SetFxActsOn { seq, lane, acts_on };
    x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    // It does so only with an effect that is on.
    let effects = |bypassed: &[bool]| {
        let effect = |bypass: &bool| InputFxRow {
            kind: InputFxKindRow::Velocity {
                scale: 100,
                offset: 0,
                min: 1,
                max: 127,
                fixed: None,
            },
            bypass: *bypass,
        };
        let chain = bypassed.iter().map(effect).collect();
        let edit = LaneEdit::SetInputFx { seq, lane, chain };
        x.s.edit(EditCommand::Lane { edit }, None).unwrap();
        source(2)
    };
    assert_eq!(effects(&[true, false]), LoopSource::Playback);
    assert_eq!(effects(&[true]), LoopSource::LiveInstrument, "bypassed");
    assert_eq!(effects(&[]), LoopSource::LiveInstrument, "none");
    assert_eq!(effects(&[false]), LoopSource::Playback);
    x.s.set_lane_mute(seq, lane, false).unwrap();
    assert_eq!(source(2), LoopSource::LiveInstrument);
    x.s.close().unwrap();

    reset_host();
    let x = App::new(&[On::Bus], false);
    x.monitor(2, MonitorModeRow::Input);
    // The input is muted, and does not come to the bus.
    assert_eq!(x.row(), (LoopSource::LiveInstrument, true));
    x.s.set_strip_mute(x.mic, false).unwrap();
    assert_eq!(x.row(), (LoopSource::LiveAudio, true));
    x.monitor(1, MonitorModeRow::Off);
    assert_eq!(x.row(), (LoopSource::LiveInstrument, true));
    x.monitor(2, MonitorModeRow::Off);
    assert_eq!(x.row(), (LoopSource::Playback, false));
    x.s.close().unwrap();
}

/// How sound that is live does not come to the bus with the looper.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Unheard {
    Muted,
    /// The track is soloed.
    NotSoloed,
    VcaMuted,
    /// Its fader is all the way down, or that of its VCA.
    FadedOut,
    VcaFadedOut,
    /// It goes there through a send alone, that is at -inf, or off.
    SendAtZero,
    SendOff,
    /// It goes there through another bus, that is muted.
    BusMuted,
    /// By the song's automation.
    MutedByAutomation,
}

use Unheard::*;

impl Unheard {
    const ALL: [Unheard; 9] = [
        Muted,
        NotSoloed,
        VcaMuted,
        FadedOut,
        VcaFadedOut,
        SendAtZero,
        SendOff,
        BusMuted,
        MutedByAutomation,
    ];

    /// Has it hold for `strip` alone. The song's last bus has the looper.
    fn set(self, song: &mut Song, strip: StripId) {
        let bus = match song.b.doc().mixer().strip(strip).unwrap().output {
            Output::Bus(bus) => bus,
            Output::Master => panic!("not on the bus"),
        };
        let b = &mut song.b;
        let vca = |b: &mut Builder| {
            let new = GroupCmd::NewVca {
                name: "VCA".into(),
                colour: Swatch::Red,
                members: vec![strip],
            };
            b.run(Command::Groups(new)).unwrap();
            *b.doc().mixer().vcas().keys().next().unwrap()
        };
        let mut mute = false;
        match self {
            Muted => mute = true,
            NotSoloed => {
                let strip = song.strips[0];
                b.mixer(MixerCmd::SetSolo { strip, solo: true }).unwrap();
            }
            VcaMuted => {
                let vca = vca(b);
                let cmd = GroupCmd::SetVcaMute { vca, mute: true };
                b.run(Command::Groups(cmd)).unwrap();
            }
            FadedOut => {
                let gain_db = GAIN_FLOOR_DB;
                b.mixer(MixerCmd::SetGain { strip, gain_db }).unwrap();
            }
            VcaFadedOut => {
                let vca = vca(b);
                let gain_db = GAIN_FLOOR_DB;
                let cmd = GroupCmd::SetVcaLevel { vca, gain_db };
                b.run(Command::Groups(cmd)).unwrap();
            }
            SendAtZero | SendOff => {
                // Else it goes to a bus that nobody hears.
                let quiet = b.bus("Quiet").unwrap();
                let output = Output::Bus(quiet);
                b.mixer(MixerCmd::SetOutput { strip, output }).unwrap();
                let cmd = MixerCmd::SetMute {
                    strip: quiet,
                    mute: true,
                };
                b.mixer(cmd).unwrap();
                let mut send = AuxSend::new(bus);
                match self {
                    SendOff => send.enabled = false,
                    _ => send.level_db = GAIN_FLOOR_DB,
                }
                b.mixer(MixerCmd::AddSend { strip, send }).unwrap();
            }
            BusMuted => {
                let between = b.bus("Between").unwrap();
                let output = Output::Bus(between);
                b.mixer(MixerCmd::SetOutput { strip, output }).unwrap();
                let output = Output::Bus(bus);
                let strip = between;
                b.mixer(MixerCmd::SetOutput { strip, output }).unwrap();
                b.mixer(MixerCmd::SetMute { strip, mute: true }).unwrap();
            }
            MutedByAutomation => {
                let auto = b.lane(song.seq, "Auto", None).unwrap();
                let mute = EventBody::automation(AutomationTarget::StripMute(strip), 1.0);
                b.event(song.seq, auto, 0, mute).unwrap();
            }
        }
        b.mixer(MixerCmd::SetMute { strip, mute }).unwrap();
    }
}

/// Live sound that does not come to the looper leaves the song's own sound
/// in its place.
fn only_the_track_comes(live: usize) {
    for how in Unheard::ALL {
        let _g = serial(700);
        let x = App::with(&[On::Bus], false, |song| how.set(song, song.strips[live]));
        for i in [1, 2] {
            let is = i == live;
            let mode = if is {
                MonitorModeRow::Input
            } else {
                MonitorModeRow::Off
            };
            x.monitor(i, mode);
        }
        let off = x.record().remove(0);
        assert!(off.iter().all(|o| o.abs() <= 1), "{how:?}: {off:?}");
        if how != MutedByAutomation {
            assert_eq!(x.row(), (LoopSource::Playback, false), "{how:?}");
        }
        x.s.close().unwrap();
    }
}

#[test]
fn an_input_that_does_not_come_to_the_looper_does_not_move_the_track() {
    only_the_track_comes(1);
}

#[test]
fn a_synth_that_does_not_come_to_the_looper_does_not_move_the_track() {
    only_the_track_comes(2);
}

/// A send before the fader does not mind that one, and a send that is up
/// carries the input.
#[test]
fn an_input_that_comes_through_a_send_is_live() {
    for pre_fader in [false, true] {
        let _g = serial(700);
        let x = App::with(&[On::Bus], false, |song| {
            let strip = song.strips[1];
            SendAtZero.set(song, strip);
            let was = song.b.doc().mixer().strip(strip).unwrap().sends[0];
            let send = AuxSend {
                level_db: -6.0,
                pre_fader,
                ..was
            };
            let index = 0;
            let cmd = MixerCmd::EditSend { strip, index, send };
            song.b.mixer(cmd).unwrap();
            if pre_fader {
                let gain_db = GAIN_FLOOR_DB;
                song.b.mixer(MixerCmd::SetGain { strip, gain_db }).unwrap();
            }
        });
        assert_eq!(x.row(), (LoopSource::LiveAudio, true), "{pre_fader}");
        x.s.close().unwrap();
    }
}

/// The device plays what is rendered `BUFFER + LATENCY` frames later: a key
/// that sounds from the next block on answers what is heard so long before.
#[test]
fn a_key_in_a_session_lands_where_the_song_was_heard() {
    const BUFFER: u32 = 2_048;
    const LATENCY: u32 = 7_200;
    let _g = serial(700);
    set_fake_input(None);
    debug_fake_device(Some((BUFFER, LATENCY)));
    debug_offline_tone(true);
    struct Plain;
    impl Drop for Plain {
        fn drop(&mut self) {
            debug_hold_offline(false);
            debug_offline_tone(false);
            debug_fake_device(None);
        }
    }
    let _plain = Plain;
    let x = App::new(&[On::Strip(2)], false);
    x.monitor(2, MonitorModeRow::Input);
    x.one_bar();
    x.s.play(x.seq).unwrap();
    let press = Press::Loop(LoopId::One);
    x.s.looper_press(x.slots[0], press, 0).unwrap();
    x.wait(0, LoopState::Recording);
    let start = Instant::now();
    x.until("the middle", |_| start.elapsed().as_millis() > 700);
    // Nothing is rendered while this looks where the song is.
    debug_hold_offline(true);
    std::thread::sleep(Duration::from_millis(100));
    let tick = x.s.transport().unwrap().tick;
    assert!(x.s.inject_midi("K".into(), vec![0x90, 60, 100]).unwrap());
    debug_hold_offline(false);
    x.wait(0, LoopState::Playing);
    let layers = |x: &App| x.s.looper_now(x.slots[0]).unwrap().set;
    x.until("the layer", |x| !layers(x).loops[0].layers.is_empty());
    x.s.stop().unwrap();
    x.s.save().unwrap();
    let at = onsets(&x.layer(0), 0)[0];
    let next = tick * BEAT as i64 / 15_360;
    let heard = next - i64::from(BUFFER + LATENCY);
    let off = (at as i64 - heard).rem_euclid(BAR as i64);
    let off = if off > BAR as i64 / 2 {
        off - BAR as i64
    } else {
        off
    };
    // The place is told in ticks, of 1.6 frames.
    assert!(off.abs() <= 2, "{off}");
    x.s.close().unwrap();
}

#[test]
fn an_input_over_a_second_late_is_in_the_log() {
    let _g = serial(50_000);
    let logs = tempfile::tempdir().unwrap();
    core_fsafe::app_log::start(logs.path(), "VizDAW test").unwrap();
    let x = App::new(&[On::Strip(1)], false);
    let off = x.record().remove(0);
    assert!(off.iter().all(|o| (o - 2_000).abs() <= 1), "{off:?}");
    x.s.close().unwrap();
    core_fsafe::app_log::finish();
    let log = logs.path().join(core_fsafe::app_log::FILE_NAME);
    let log = std::fs::read_to_string(log).unwrap();
    let says = log.matches("comes in over 1 second late").count();
    assert_eq!(says, 1, "{log}");
}
