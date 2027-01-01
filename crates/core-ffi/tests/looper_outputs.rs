//! An output for each loop: what must not change (loop outputs, Task 2), and
//! what a loop with an output of its own sounds like (Task 4), and that a
//! change of it while the song plays does not click (Task 5).
//!
//! The first song has loops on their own channel only. What the main output
//! gives, to the last bit, was written down from the engine as it was before
//! loops had outputs, on Linux and on macOS.
//!
//! One test at a time, in a process of its own: the plug-in host is
//! process-wide.

mod common;

use core_dsp::looper::{CHUNK_FRAMES, LoopId, LoopSource, LoopState, Press};
use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::{EffectNode, InsertFactory, TestInserts};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::transport::PlayState;
use core_host::PluginHost;
use core_host::builtin::looper::{LayerSound, LoopStore, StoreEvent, looper_ref};
use core_host::shelf::ShelfFactory;
use core_media::caf::{CafWriter, WriteMode};
use core_media::loops::read_layer;
use core_media::stream::{DiskMode, MediaFile};
use core_model::automation::AutomationTarget;
use core_model::command::looper::{LoopChange, LooperCmd, NewLoop};
use core_model::command::{Command, LaneCmd, MixerCmd, NewMedia, RoutingCmd, SettingsCmd};
use core_model::document::Document;
use core_model::event::{EventBody, Fade};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{AnyId, PluginInstanceId, SeqId, StripId};
use core_model::looper::{LoopUnit, loop_sets};
use core_model::mixer::{AuxSend, GAIN_FLOOR_DB, Output, PluginRef, PluginSlot, StripKind};
use core_model::time::Tick;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::{
    BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSettingsRow, BounceSourceRow,
    ContainerRow, JobStateRow, Session, set_bounce_settings,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(None);
    reset_host();
    set_bounce_settings(BounceSettingsRow {
        tail_cap_ms: 10_000,
    });
    g
}

const SR: u32 = 48_000;
/// A beat at 120 BPM and [`SR`].
const BEAT: usize = 24_000;
/// What is compared: five seconds.
const HEARD: usize = 5 * SR as usize;
/// The song's own file: four bars.
const SONG: usize = 16 * BEAT;

/// Never the same twice, at −14 dB. Without functions that differ from one
/// machine to another.
fn noise(seed: u64) -> impl Fn(usize) -> f32 {
    move |i| {
        let mut x = (i as u64 ^ (seed << 40)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((x >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * 0.2
    }
}

/// Writes a stereo file; the hash the song keeps of it.
fn write(pkg: &Path, path: &str, samples: &[[f32; 2]]) -> String {
    let path = pkg.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mode = WriteMode::Normal;
    let mut w = CafWriter::create(&path, SR, 2, BitDepth::Float32, mode).unwrap();
    w.write(samples.as_flattened()).unwrap();
    w.finish().unwrap().content_hash
}

/// The app's processors, and the test plug-ins beside them.
struct Both(ShelfFactory, TestInserts);

impl InsertFactory for Both {
    fn make(
        &mut self,
        slot: &PluginSlot,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Box<dyn EffectNode>, String> {
        if slot.plugin.id.starts_with(TestInserts::PREFIX) {
            self.1.make(slot, sample_rate, max_frames)
        } else {
            self.0.make(slot, sample_rate, max_frames)
        }
    }
}

/// Where a plug-in is that delays by 480 frames.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Late {
    Nowhere,
    BeforeTheLooper,
    AfterIt,
    OnTheBus,
}

const PLACES: [Late; 4] = [
    Late::Nowhere,
    Late::BeforeTheLooper,
    Late::AfterIt,
    Late::OnTheBus,
];

struct Song {
    doc: Document,
    seq: SeqId,
    pkg: PathBuf,
    _dir: tempfile::TempDir,
}

/// Puts a layer of noise on a loop, `beats` beats of it from beat `offset`.
fn layer(
    b: &mut Builder,
    pkg: &Path,
    (slot, seq): (PluginInstanceId, SeqId),
    loop_: u8,
    (beats, offset): (Option<u32>, f64),
    frames: f64,
) {
    let sound = noise(slot.0 * 2 + u64::from(loop_));
    let count = frames.round() as usize;
    let samples: Vec<_> = (0..count).map(|i| [sound(i), -0.5 * sound(i)]).collect();
    layer_of(
        b,
        pkg,
        (slot, seq),
        loop_,
        (beats, offset),
        frames,
        &samples,
    );
}

/// Puts a layer of `samples` on a loop.
fn layer_of(
    b: &mut Builder,
    pkg: &Path,
    (slot, seq): (PluginInstanceId, SeqId),
    loop_: u8,
    (beats, offset): (Option<u32>, f64),
    frames: f64,
    samples: &[[f32; 2]],
) {
    let seed = slot.0 * 2 + u64::from(loop_);
    let path = format!("Media/Loops/{seed}.caf");
    let count = samples.len();
    let content_hash = write(pkg, &path, samples);
    let unit = match beats {
        Some(_) => LoopUnit::Beats,
        None => LoopUnit::Free,
    };
    b.run(Command::Looper(LooperCmd::AddLayer {
        slot,
        seq,
        loop_,
        media: NewMedia {
            path,
            sample_rate: SR,
            channels: 2,
            length_frames: count as u64,
            content_hash,
            name: format!("Loop {seed}"),
        },
        row: NewLoop {
            unit,
            count: 0,
            beats,
            frames_exact: frames,
            rate: f64::from(SR),
            bpm: 120.0,
            beats_per_bar: 4,
            offset_beats: offset,
            on: true,
            speed: 1.0,
            reversed: false,
        },
    }))
    .unwrap();
}

/// A song of one track that plays `sound`, its channel, and where it is.
fn one_track(sound: &[[f32; 2]]) -> (Builder, SeqId, StripId, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("P.vizdaw");
    let mut b = Builder::new();
    b.run(Command::Settings(SettingsCmd::SetFormat {
        format: AudioFormat {
            sample_rate: SR,
            depth: BitDepth::Float32,
        },
        swaps: Vec::new(),
    }))
    .unwrap();
    let (seq, lane) = b.sequence("Song", "Keys", None).unwrap();
    let count = sound.len() as u64;
    let m = b.media("Media/keys.caf", count, 2).unwrap();
    let none = Fade::default();
    b.region(seq, lane, 0, m, 0, count, 0.0, none, none)
        .unwrap();
    write(&pkg, "Media/keys.caf", sound);
    let strip = {
        let mixer = b.doc().mixer();
        let track = |s: &&StripId| {
            let strip = mixer.strip(**s).unwrap();
            matches!(strip.kind, StripKind::AudioPath(_))
        };
        *mixer.order().iter().find(track).unwrap()
    };
    (b, seq, strip, pkg, dir)
}

/// What the track plays.
fn keys() -> Vec<[f32; 2]> {
    let keys = noise(99);
    (0..SONG).map(|i| [keys(i) * 0.5, keys(i + 7)]).collect()
}

/// A track with a file, a looper with two uneven loops, one reversed and one
/// at half speed, two later effects, a send, and a mute that is automated.
/// The send feeds a bus with a looper of its own.
fn song(late: Late) -> Song {
    let (mut b, seq, strip, pkg, dir) = one_track(&keys());
    let delay = |b: &mut Builder, on: StripId, here: Late| {
        if here == late {
            let plugin = TestInserts::plugin("latency=480");
            b.insert(on, plugin).unwrap();
        }
    };

    delay(&mut b, strip, Late::BeforeTheLooper);
    let slot = b.insert(strip, looper_ref()).unwrap();
    delay(&mut b, strip, Late::AfterIt);
    for effect in ["gain=0.7", "gain=1.3"] {
        b.insert(strip, TestInserts::plugin(effect)).unwrap();
    }
    layer(&mut b, &pkg, (slot, seq), 0, (Some(3), 1.0), 72_000.0);
    layer(&mut b, &pkg, (slot, seq), 1, (None, 0.377), 17_771.0);
    for (loop_, change) in [
        (0, LoopChange::Reverse(true)),
        (0, LoopChange::Level(-3.5)),
        (1, LoopChange::Half(true)),
    ] {
        b.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_,
            change,
        }))
        .unwrap();
    }

    let bus = b.bus("Echo").unwrap();
    let mut send = AuxSend::new(bus);
    send.level_db = -6.0;
    b.mixer(MixerCmd::AddSend { strip, send }).unwrap();
    let on_bus = b.insert(bus, looper_ref()).unwrap();
    delay(&mut b, bus, Late::OnTheBus);
    b.insert(bus, TestInserts::plugin("gain=0.9")).unwrap();
    layer(&mut b, &pkg, (on_bus, seq), 0, (Some(5), 0.0), 120_000.0);

    // Off a block's edge, and off a beat.
    let auto = b.lane(seq, "Auto", None).unwrap();
    for (tick, mute) in [(0, 0.0), (6 * Q + 101, 1.0), (7 * Q + 37, 0.0)] {
        let body = EventBody::automation(AutomationTarget::StripMute(strip), mute);
        b.event(seq, auto, tick, body).unwrap();
    }
    assert_eq!(b.doc().mixer().strip(bus).unwrap().output, Output::Master);
    Song {
        doc: b.finish(),
        seq,
        pkg,
        _dir: dir,
    }
}

/// An engine that has a song, and plays it.
struct Stage<'a> {
    song: &'a Song,
    engine: Engine,
    out: OfflineBackend,
    stores: Vec<(PluginInstanceId, Arc<LoopStore>)>,
    heard: Vec<[f32; 2]>,
    until: Instant,
    _host: PluginHost,
}

impl Stage<'_> {
    /// Plays blocks of `sizes` in turn until so many frames were given.
    fn play(&mut self, sizes: &mut dyn Iterator<Item = &u32>, frames: usize) {
        while self.heard.len() < frames {
            self.engine.streamer().service();
            let n = *sizes.next().unwrap();
            self.out.block(n);
            if !self.heard.is_empty() || self.engine.state() != PlayState::Stopped {
                let (l, r) = self.out.output(n);
                self.heard.extend(l.iter().zip(r).map(|(l, r)| [*l, *r]));
            }
            assert!(Instant::now() < self.until, "it does not play");
        }
    }

    /// The loopers get what `doc` says of them.
    fn show(&self, doc: &Document) {
        for (slot, store) in &self.stores {
            let (_, set) = loop_sets(doc).find(|(s, _)| s == slot).unwrap();
            store.show(set, &|m| {
                let path = self.song.pkg.join(&doc.media().get(&m)?.path);
                Some(LayerSound::new(&read_layer(&path).ok()?))
            });
        }
    }
}

impl Song {
    /// What the main output gives from bar 1, in blocks of `sizes` in turn.
    fn play(&self, sizes: &[u32]) -> Vec<[f32; 2]> {
        self.play_for(sizes, HEARD)
    }

    /// The same for so many frames.
    fn play_for(&self, sizes: &[u32], frames: usize) -> Vec<[f32; 2]> {
        let mut stage = self.stage(*sizes.iter().max().unwrap());
        let late = stage.engine.latency_frames() as usize;
        stage.play(&mut sizes.iter().cycle(), late + frames);
        let mut heard = stage.heard;
        heard.drain(..late);
        heard.truncate(frames);
        heard
    }

    /// An engine for blocks of up to `max` that has just been told to play.
    fn stage(&self, max: u32) -> Stage<'_> {
        let rate = f64::from(SR);
        let mut host = PluginHost::new(rate, max).unwrap();
        host.sync(&self.doc);
        host.wait_ready(Duration::from_secs(30));
        let mut cfg = EngineConfig::new(rate);
        cfg.max_frames = max;
        cfg.disk = DiskMode::Manual;
        let sinks = Box::new(OfflineSinks::new(1 << 16));
        let (mut engine, renderer) = Engine::new(cfg, sinks).unwrap();
        engine.set_insert_factory(Box::new(Both(host.factory(), TestInserts::new())));
        let file = |m: &core_model::document::MediaItem| MediaFile {
            id: m.id,
            path: self.pkg.join(&m.path),
        };
        engine.set_media(self.doc.media().values().map(file).collect());
        engine.load(&self.doc, self.seq).unwrap();
        engine.set_loop(false).unwrap();
        engine.locate_tick(Tick(0)).unwrap();
        let mut out = OfflineBackend::new(rate, max);
        out.start(renderer).unwrap();
        let slots = loop_sets(&self.doc).map(|(slot, _)| slot);
        let mut stage = Stage {
            song: self,
            engine,
            out,
            stores: slots.map(|s| (s, host.looper(s).unwrap())).collect(),
            heard: Vec::new(),
            until: Instant::now() + common::wait_limit(),
            _host: host,
        };
        stage.show(&self.doc);
        // Stopped, until they are ready.
        for _ in 0..4 {
            while (stage.stores.iter()).any(|(_, s)| s.view().loading != [false; 2]) {
                assert!(Instant::now() < stage.until, "the loops are not ready");
                stage.stores.iter().for_each(|(_, s)| drop(s.events()));
                stage.out.block(max);
                std::thread::yield_now();
            }
            stage.out.block(max);
        }
        stage.engine.play().unwrap();
        stage
    }

    /// The same song with its loopers bypassed.
    fn without_loops(mut self) -> Song {
        let mut b = Builder::from_doc(self.doc.clone());
        for (slot, _) in loop_sets(&self.doc) {
            b.mixer(MixerCmd::SetBypass { slot, bypass: true }).unwrap();
        }
        self.doc = b.finish();
        self
    }
}

fn loudest(a: &[[f32; 2]]) -> f32 {
    a.as_flattened().iter().fold(0.0, |m, x| m.max(x.abs()))
}

/// FNV-1a over the bits of every sample, in order.
fn hash(sound: &[[f32; 2]]) -> u64 {
    let bytes = sound.as_flattened().iter().flat_map(|x| {
        assert!(x.is_finite());
        x.to_bits().to_le_bytes()
    });
    bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

const BLOCKS: [&[u32]; 4] = [&[64], &[480], &[1024], &[1, 63, 257, 1024]];

/// By place of the delay ([`PLACES`]), then by blocks ([`BLOCKS`]). Blocks of
/// 64 give others: the mute falls on the start of a part of a block, which is
/// up to 32 frames away.
type Hashes = [[u64; 4]; 4];

const LINUX: Hashes = [
    [
        0xf459_da6c_d674_f415,
        0x47ee_fbd9_f231_adba,
        0x47ee_fbd9_f231_adba,
        0x47ee_fbd9_f231_adba,
    ],
    [
        0xe3dd_c020_9fc1_263b,
        0xbe0a_8fc0_df24_b910,
        0xbe0a_8fc0_df24_b910,
        0xbe0a_8fc0_df24_b910,
    ],
    [
        0x57aa_2008_1709_2e9b,
        0x173f_770b_7f9d_81f9,
        0x173f_770b_7f9d_81f9,
        0x173f_770b_7f9d_81f9,
    ],
    [
        0xe8a6_5ebc_5381_94ff,
        0x4c09_a80c_8a57_39ee,
        0x4c09_a80c_8a57_39ee,
        0x4c09_a80c_8a57_39ee,
    ],
];
/// Taken on its own machine; it came out the same.
const MACOS: Hashes = LINUX;

/// A song whose loops are all on "This channel" sounds as it did before
/// there was another output, to the last bit.
#[test]
fn loops_on_their_channel_render_as_before() {
    let _g = serial();
    let want = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        LINUX
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        MACOS
    } else {
        eprintln!("skipped: nothing is written down for this system");
        return;
    };
    // The loops are heard, and the mute is.
    let (all, dry) = (
        song(Late::Nowhere).play(&[480]),
        song(Late::Nowhere).without_loops().play(&[480]),
    );
    for beat in 0..HEARD / BEAT {
        let at = beat * BEAT..(beat + 1) * BEAT;
        let off = all[at.clone()].iter().zip(&dry[at]);
        let most = off.map(|(a, d)| (a[0] - d[0]).abs()).fold(0.0, f32::max);
        assert!(most > 0.01, "no loop in beat {beat}");
    }
    let muted = 6 * BEAT + BEAT / 2..7 * BEAT;
    assert_eq!(loudest(&dry[muted]), 0.0, "the mute");
    assert!(loudest(&dry[8 * BEAT..]) > 0.05, "after the mute");

    let got = PLACES.map(|late| {
        let song = song(late);
        BLOCKS.map(|sizes| hash(&song.play(sizes)))
    });
    let show = |h: Hashes| {
        h.map(|r| r.map(|x| format!("{x:#018x}")).join(", "))
            .join("\n")
    };
    assert_eq!(show(got), show(want), "got (left), written down (right)");
}

// ---- A loop with an output of its own ----

/// What the tests below hear: five beats.
const FIVE: usize = 5 * BEAT;

/// A region comes in over 5 ms at the start of the song; a loop does not.
const FADE: usize = 240;

/// Where plug-ins are that delay.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Delays {
    before: bool,
    after: bool,
    on_bus: bool,
}

const NONE: Delays = Delays {
    before: false,
    after: false,
    on_bus: false,
};

/// All eight combinations.
fn delays() -> impl Iterator<Item = Delays> {
    (0..8).map(|i| Delays {
        before: i & 1 != 0,
        after: i & 2 != 0,
        on_bus: i & 4 != 0,
    })
}

/// A track with a looper on its channel, and a bus that nothing goes to.
struct Channel {
    b: Builder,
    seq: SeqId,
    strip: StripId,
    slot: PluginInstanceId,
    bus: StripId,
    pkg: PathBuf,
    dir: tempfile::TempDir,
}

impl Channel {
    /// The track plays `sound`. `late` is the plug-in that delays.
    fn with(d: Delays, late: &PluginRef, sound: &[[f32; 2]]) -> Channel {
        let (mut b, seq, strip, pkg, dir) = one_track(sound);
        if d.before {
            b.insert(strip, late.clone()).unwrap();
        }
        let slot = b.insert(strip, looper_ref()).unwrap();
        if d.after {
            b.insert(strip, late.clone()).unwrap();
        }
        let bus = b.bus("Echo").unwrap();
        if d.on_bus {
            b.insert(bus, late.clone()).unwrap();
        }
        Channel {
            b,
            seq,
            strip,
            slot,
            bus,
            pkg,
            dir,
        }
    }

    /// With delays of 480 frames.
    fn new(d: Delays, sound: &[[f32; 2]]) -> Channel {
        Channel::with(d, &TestInserts::plugin("latency=480"), sound)
    }

    /// Loop `loop_` is `samples`, so many beats from the song's start.
    fn put(&mut self, loop_: u8, beats: u32, samples: &[[f32; 2]]) {
        let at = (self.slot, self.seq);
        let frames = samples.len() as f64;
        let (b, pkg) = (&mut self.b, &self.pkg);
        layer_of(b, pkg, at, loop_, (Some(beats), 0.0), frames, samples);
    }

    fn route(&mut self, loop_: u8, output: Option<Output>) {
        let (slot, change) = (self.slot, LoopChange::Output(output));
        let cmd = LooperCmd::Set {
            slot,
            loop_,
            change,
        };
        self.b.run(Command::Looper(cmd)).unwrap();
    }

    fn output(&mut self, strip: StripId, output: Output) {
        let cmd = MixerCmd::SetOutput { strip, output };
        self.b.mixer(cmd).unwrap();
    }

    fn gain(&mut self, strip: StripId, gain_db: f64) {
        self.b.mixer(MixerCmd::SetGain { strip, gain_db }).unwrap();
    }

    /// Another track, which plays `samples` once into `bus`, on a channel at
    /// 0 dB and centred.
    fn track(&mut self, samples: &[[f32; 2]], bus: StripId) {
        let (b, seq) = (&mut self.b, self.seq);
        let lane = b.lane(seq, "Loop", None).unwrap();
        let add = RoutingCmd::AddOutput {
            name: "Loop".into(),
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
        let count = samples.len() as u64;
        let m = b.media("Media/loop.caf", count, 2).unwrap();
        let none = Fade::default();
        b.region(seq, lane, 0, m, 0, count, 0.0, none, none)
            .unwrap();
        write(&self.pkg, "Media/loop.caf", samples);
        let strip = b.strip_of(StripKind::AudioPath(path.unwrap())).unwrap();
        assert_ne!(strip, self.strip);
        self.output(strip, Output::Bus(bus));
    }

    fn done(self) -> Song {
        Song {
            doc: self.b.finish(),
            seq: self.seq,
            pkg: self.pkg,
            _dir: self.dir,
        }
    }
}

/// `beats` beats of noise, its sides unlike.
fn sound(seed: u64, beats: usize) -> Vec<[f32; 2]> {
    let sound = noise(seed);
    let both = |i| [sound(i), -0.5 * sound(i)];
    (0..beats * BEAT).map(both).collect()
}

fn silence() -> Vec<[f32; 2]> {
    vec![[0.0; 2]; SONG]
}

/// No sample is off by more than 1e-6, and there is something to hear in
/// every beat.
#[track_caller]
fn near(got: &[[f32; 2]], want: &[[f32; 2]], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    for (i, beat) in want.chunks(BEAT).enumerate() {
        assert!(loudest(beat) > 0.02, "{what}: beat {i} is silent");
    }
    let off = |i: &usize| {
        let (g, w) = (got[*i], want[*i]);
        !((g[0] - w[0]).abs() <= 1e-6 && (g[1] - w[1]).abs() <= 1e-6)
    };
    let wrong: Vec<_> = (0..got.len()).filter(off).collect();
    if let Some(i) = wrong.first() {
        let n = wrong.len();
        panic!(
            "{what}: {n} frames differ, the first is {i}: {:?} and not {:?}",
            got[*i], want[*i]
        );
    }
}

/// One click at the start of each of two loops, Loop 1's on the left and
/// Loop 2's on the right: wherever Loop 1 goes, both land on the same frame,
/// and where they do when neither is routed.
#[test]
fn a_routed_loop_is_heard_in_time() {
    let _g = serial();
    for d in delays() {
        let song = |routed: bool| {
            let mut c = Channel::new(d, &silence());
            for (loop_, click) in [(0, [0.5, 0.0]), (1, [0.0, 0.5])] {
                let mut samples = vec![[0.0; 2]; 2 * BEAT];
                samples[0] = click;
                c.put(loop_, 2, &samples);
            }
            if routed {
                c.route(0, Some(Output::Bus(c.bus)));
            }
            c.done()
        };
        let clicks = |heard: &[[f32; 2]]| {
            [0, 1].map(|side| {
                let loud = |i: &usize| heard[*i][side].abs() > 1e-3;
                (0..heard.len()).filter(loud).collect::<Vec<_>>()
            })
        };
        let (channel, bus) = (song(false), song(true));
        for sizes in BLOCKS {
            let what = format!("{d:?} {sizes:?}");
            let want = clicks(&channel.play_for(sizes, FIVE));
            assert_eq!(want[0], [0, 2 * BEAT, 4 * BEAT], "{what}: not routed");
            assert_eq!(want[0], want[1], "{what}: not routed");
            let heard = bus.play_for(sizes, FIVE);
            assert_eq!(clicks(&heard), want, "{what}");
            // Loop 1 went through the bus: its pan is one more centre.
            let centre = std::f32::consts::FRAC_1_SQRT_2;
            for (side, level) in [(0, 0.5 * centre * centre), (1, 0.5 * centre)] {
                for &i in &want[side] {
                    let off = (heard[i][side] - level).abs();
                    assert!(off < 1e-6, "{what}: {:?} at {i}", heard[i]);
                }
            }
        }
    }
}

/// A routed loop sounds as its file does on a track of its own that goes to
/// the same bus, at 0 dB and centred. Its channel plays beside it, with its
/// fader and its pan elsewhere.
#[test]
fn a_routed_loop_enters_as_a_centred_channel() {
    let _g = serial();
    let samples = sound(5, 8);
    for d in delays() {
        let song = |routed: bool| {
            let mut c = Channel::new(d, &keys());
            let (strip, bus) = (c.strip, c.bus);
            c.gain(strip, -9.0);
            c.b.mixer(MixerCmd::SetPan { strip, pan: 0.7 }).unwrap();
            if routed {
                c.put(0, 8, &samples);
                c.route(0, Some(Output::Bus(bus)));
            } else {
                c.track(&samples, bus);
            }
            c.done()
        };
        let (routed, track) = (song(true), song(false));
        for sizes in BLOCKS {
            let what = format!("{d:?} {sizes:?}");
            let (got, want) = (routed.play_for(sizes, FIVE), track.play_for(sizes, FIVE));
            near(&got[FADE..], &want[FADE..], &what);
        }
    }
}

/// The mix a session bounces: its first `frames`.
fn bounce(song: &Song, frames: usize) -> Vec<[f32; 2]> {
    core_model::file::save(&song.doc, &song.pkg).unwrap();
    let s = Session::open(song.pkg.display().to_string()).unwrap();
    let path = song.pkg.with_file_name("mix.wav");
    let id = s
        .bounce(BounceRequestRow {
            seq: song.seq.0,
            source: BounceSourceRow::Mix,
            range: BounceRangeRow::Song,
            container: ContainerRow::Wav,
            depth: BitDepthRow::Float32,
            rate: SR,
            dither: false,
            path: Some(path.display().to_string()),
            add_to_project: false,
            replace: true,
            loudness: None,
        })
        .unwrap();
    let until = Instant::now() + common::wait_limit();
    let job = loop {
        s.idle().unwrap();
        let job = s.job(id).unwrap();
        if job.state != JobStateRow::Running {
            break job;
        }
        assert!(Instant::now() < until, "the bounce does not end");
        std::thread::yield_now();
    };
    assert_eq!(job.state, JobStateRow::Done, "{job:?}");
    assert_eq!(job.problems, Vec::<String>::new());
    s.close().unwrap();
    let wav = std::fs::read(&path).unwrap();
    let mut at = 12;
    while &wav[at..at + 4] != b"data" {
        let n = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        at += 8 + n + (n & 1);
    }
    let f = |c: &[u8]| f32::from_le_bytes(c.try_into().unwrap());
    let all = wav[at + 8..].chunks_exact(8);
    all.take(frames).map(|c| [f(&c[..4]), f(&c[4..])]).collect()
}

/// A bounce of routed loops is Play from the start, to the last bit. The
/// plug-in that delays is the app's limiter: a session has no others.
#[test]
fn a_bounce_has_routed_loops_as_play_does() {
    let _g = serial();
    let limiter = core_host::builtin::builtin_ref("limiter").unwrap();
    for d in delays() {
        let song = |routed: bool| {
            let mut c = Channel::with(d, &limiter, &keys());
            c.put(0, 3, &sound(5, 3));
            c.put(1, 2, &sound(6, 2));
            if routed {
                c.route(0, Some(Output::Bus(c.bus)));
                c.route(1, Some(Output::Master));
            }
            c.gain(c.strip, GAIN_FLOOR_DB);
            c.done()
        };
        let routed = song(true);
        let got = bounce(&routed, FIVE);
        for (i, beat) in got.chunks(BEAT).enumerate() {
            assert!(loudest(beat) > 0.02, "{d:?}: beat {i} is silent");
        }
        // The fader is down, so all of it is what the outputs give.
        assert_eq!(loudest(&bounce(&song(false), FIVE)), 0.0, "{d:?}");
        for sizes in BLOCKS {
            let want = routed.play_for(sizes, FIVE);
            let first = (0..FIVE).find(|&i| got[i] != want[i]);
            assert_eq!((got.len(), first), (want.len(), None), "{d:?} {sizes:?}");
        }
    }
}

/// A looper on a bus: its loop goes to another bus, past the fader of the
/// first, and comes in time.
#[test]
fn a_looper_on_a_bus_routes_too() {
    let _g = serial();
    let samples = sound(5, 8);
    let late = || TestInserts::plugin("latency=480");
    let song = |routed: bool| {
        let mut c = Channel::new(NONE, &keys());
        let (slot, strip, echo) = (c.slot, c.strip, c.bus);
        c.output(strip, Output::Bus(echo));
        c.b.insert(echo, late()).unwrap();
        c.b.mixer(MixerCmd::MoveInsert {
            slot,
            strip: echo,
            index: 1,
        })
        .unwrap();
        c.b.insert(echo, late()).unwrap();
        c.gain(echo, GAIN_FLOOR_DB);
        let far = c.b.bus("Far").unwrap();
        c.b.insert(far, late()).unwrap();
        if routed {
            c.put(0, 8, &samples);
            c.route(0, Some(Output::Bus(far)));
        } else {
            c.track(&samples, far);
        }
        c.done()
    };
    let (routed, track) = (song(true), song(false));
    for sizes in BLOCKS {
        let (got, want) = (routed.play_for(sizes, FIVE), track.play_for(sizes, FIVE));
        near(&got[FADE..], &want[FADE..], &format!("{sizes:?}"));
    }
}

/// With its loops routed away, a channel is to the last bit what it is
/// without any.
#[test]
fn the_dry_sound_stays() {
    let _g = serial();
    let tone = |i: usize| (i as f32 * 0.057).sin() * 0.3;
    let tone: Vec<_> = (0..SONG).map(|i| [tone(i), tone(i + 11)]).collect();
    let all = Delays {
        before: true,
        after: true,
        on_bus: true,
    };
    for d in [NONE, all] {
        let song = |loops: bool, mute: bool| {
            let mut c = Channel::new(d, &tone);
            let (strip, bus) = (c.strip, c.bus);
            c.gain(strip, -4.5);
            c.b.mixer(MixerCmd::SetPan { strip, pan: -0.3 }).unwrap();
            if loops {
                c.put(0, 3, &sound(5, 3));
                c.put(1, 2, &sound(6, 2));
                c.route(0, Some(Output::Bus(bus)));
                c.route(1, Some(Output::Bus(bus)));
            }
            // What they are heard through.
            c.b.mixer(MixerCmd::SetMute { strip: bus, mute }).unwrap();
            c.done()
        };
        let (dry, away, heard) = (song(false, true), song(true, true), song(true, false));
        for sizes in BLOCKS {
            let bits = |s: &Song| {
                let heard = s.play_for(sizes, FIVE);
                assert!(loudest(&heard) > 0.05);
                hash(&heard)
            };
            let want = bits(&dry);
            assert_eq!(bits(&away), want, "{d:?} {sizes:?}");
            assert_ne!(bits(&heard), want, "{d:?} {sizes:?}: no loop plays");
        }
    }
}

/// The channel's fader does not touch a routed loop. Its mute silences it,
/// automated too, and it comes back at the level it had.
#[test]
fn a_channels_mute_silences_a_routed_loop() {
    let _g = serial();
    let song = |mute: bool, gain_db: f64| {
        let mut c = Channel::new(NONE, &silence());
        c.put(0, 8, &sound(5, 8));
        c.route(0, Some(Output::Bus(c.bus)));
        c.gain(c.strip, gain_db);
        let auto = c.b.lane(c.seq, "Auto", None).unwrap();
        for (tick, on) in [(0, false), (2 * Q, mute), (3 * Q, false)] {
            let on = if on { 1.0 } else { 0.0 };
            let body = EventBody::automation(AutomationTarget::StripMute(c.strip), on);
            c.b.event(c.seq, auto, tick, body).unwrap();
        }
        c.done().play_for(&[480], FIVE)
    };
    let open = song(false, 0.0);
    assert!(open.chunks(BEAT).all(|b| loudest(b) > 0.02));
    assert!(song(false, GAIN_FLOOR_DB) == open, "the fader");
    let muted = song(true, 0.0);
    // A mute falls on the start of a part of a block.
    let (off, on) = (2 * BEAT, 3 * BEAT);
    assert!(muted[..off - 480] == open[..off - 480], "before");
    assert_eq!(loudest(&muted[off + 480..on - 480]), 0.0, "muted");
    assert!(muted[on + 480..] == open[on + 480..], "after");
}

/// Changing nothing but an output starts, stops and loads nothing: the store
/// asks for no audio and gives the looper no message, and the loop goes on
/// where it is. To Master it even sounds the same, but for the dip.
#[test]
fn changing_only_the_output_leaves_playback_alone() {
    let _g = serial();
    let song = {
        let mut c = Channel::new(NONE, &keys());
        c.put(0, 3, &sound(5, 3));
        c.put(1, 2, &sound(6, 2));
        c.done()
    };
    let slot = loop_sets(&song.doc).next().unwrap().0;
    let doc = |output| {
        let mut b = Builder::from_doc(song.doc.clone());
        let change = LoopChange::Output(output);
        b.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_: 0,
            change,
        }))
        .unwrap();
        b.finish()
    };
    let want = song.play_for(&[480], FIVE);

    let mut stage = song.stage(480);
    let store = Arc::clone(&stage.stores[0].1);
    let mut sizes = [480].iter().cycle();
    // Twice: `is_behind` is true if the first gave the looper a message for
    // the loop's layers that is still on its way.
    let show = |set: &core_model::looper::LoopSet| {
        for _ in 0..2 {
            store.show(set, &|m| panic!("it asks for {m:?}"));
        }
        [LoopId::One, LoopId::Two].map(|l| store.is_behind(l))
    };
    drop(store.events());
    let mut want = want;
    for (from, output) in [(BEAT, Some(Output::Master)), (3 * BEAT, None)] {
        let (at, taken) = whole_tick(&[480], from);
        stage.play(&mut sizes, at);
        assert_eq!(stage.heard.len(), at);
        let doc = doc(output);
        stage.engine.load(&doc, song.seq).unwrap();
        let before = store.view();
        let (_, set) = loop_sets(&doc).next().unwrap();
        assert_eq!(set.loops[0].output, output);
        assert_eq!(show(set), [false; 2], "{output:?}");
        stage.play(&mut sizes, at + 10 * 480);
        let after = store.view();
        for (a, b) in before.loops.iter().zip(&after.loops) {
            assert_eq!((a.state, a.on, a.layers), (b.state, b.on, b.layers));
        }
        assert_eq!(after.loading, [false; 2]);
        assert_eq!(store.events().len(), 0, "{output:?}");
        // Out, and in again once the output is changed.
        let dip = at..taken + FADE;
        want[dip.clone()].copy_from_slice(&stage.heard[dip]);
    }
    stage.play(&mut sizes, FIVE);
    near(&stage.heard[..FIVE], &want, "to Master and back");

    // The check above can fail: an edit that changes the layers is seen.
    let mut b = Builder::from_doc(song.doc.clone());
    b.run(Command::Looper(LooperCmd::Clear {
        slot,
        loops: [true, false],
    }))
    .unwrap();
    let doc = b.finish();
    let (_, set) = loop_sets(&doc).next().unwrap();
    assert_eq!(show(set), [true, false]);
}

// ---- An output that changes while the song plays ----

/// `beats` beats of a tone of 100 Hz at 0.5, from its top on. Its largest
/// step is 0.0066.
fn tone(beats: usize) -> impl Iterator<Item = f32> {
    let turn = std::f64::consts::TAU / 480.0;
    (0..beats * BEAT).map(move |i| (0.5 * (i as f64 * turn).cos()) as f32)
}

/// The tone's own largest step, the fade's, and a little.
const SMOOTH: f32 = 0.012;

/// `doc` with `loop_` of its first looper going to `output`.
fn sent(doc: &Document, loop_: u8, output: Option<Output>) -> Document {
    let slot = loop_sets(doc).next().unwrap().0;
    let change = LoopChange::Output(output);
    let mut b = Builder::from_doc(doc.clone());
    b.run(Command::Looper(LooperCmd::Set {
        slot,
        loop_,
        change,
    }))
    .unwrap();
    b.finish()
}

/// The song after another edit: the files are the same.
fn with_doc(song: &Song, doc: Document) -> Song {
    Song {
        doc,
        seq: song.seq,
        pkg: song.pkg.clone(),
        _dir: tempfile::tempdir().unwrap(),
    }
}

/// The end of a block of `sizes`, from `from` on, and the end of the first
/// one that is [`FADE`] later, where that is at a whole tick: a song that is
/// loaded anywhere else can move by a frame, with or without a looper.
fn whole_tick(sizes: &[u32], from: usize) -> (usize, usize) {
    let mut at = 0;
    let blocks = sizes.iter().cycle().map(|n| {
        at += *n as usize;
        at
    });
    let ends: Vec<_> = blocks.take_while(|at| *at < HEARD).collect();
    let taken = |at| *ends.iter().find(|end| **end >= at + FADE).unwrap();
    let whole = |at: &&usize| **at >= from && taken(**at) % 25 == 0;
    let at = *ends.iter().find(whole).unwrap();
    (at, taken(at))
}

/// What is heard of a song of which an edit is made while it plays.
struct Change {
    heard: Vec<[f32; 2]>,
    /// The frame at which the song was loaded again.
    at: usize,
    /// The first frame of the block that took the new graph.
    taken: usize,
}

impl Change {
    /// Plays `song`, which becomes `to` after two beats.
    fn play(song: &Song, to: &Document, sizes: &[u32], frames: usize) -> Change {
        let (at, _) = whole_tick(sizes, 2 * BEAT);
        let mut stage = song.stage(*sizes.iter().max().unwrap());
        let mut sizes = sizes.iter().cycle();
        stage.play(&mut sizes, at);
        assert_eq!(stage.heard.len(), at);
        let report = stage.engine.load(to, song.seq).unwrap();
        assert_eq!(report.graph.error, None);
        let graphs = stage.engine.graphs_applied();
        let mut taken = at;
        loop {
            stage.play(&mut sizes, taken + 1);
            if stage.engine.graphs_applied() > graphs {
                break;
            }
            taken = stage.heard.len();
        }
        stage.play(&mut sizes, frames);
        stage.heard.truncate(frames);
        Change {
            heard: stage.heard,
            at,
            taken,
        }
    }
}

/// The largest step between two samples of a side.
fn largest_step(heard: &[[f32; 2]]) -> f32 {
    let steps = heard.windows(2).flat_map(|w| {
        let [a, b] = [w[0], w[1]];
        [(b[0] - a[0]).abs(), (b[1] - a[1]).abs()]
    });
    steps.fold(0.0, f32::max)
}

/// No sample is off by more than 1e-6.
#[track_caller]
fn same(got: &[[f32; 2]], want: &[[f32; 2]], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    let near = |a: f32, b: f32| (a - b).abs() <= 1e-6;
    let off = |i: &usize| (0..2).any(|k| !near(got[*i][k], want[*i][k]));
    let first = (0..got.len()).find(off);
    let both = first.map(|i| (got[i], want[i]));
    assert_eq!(first, None, "{what}: {both:?}");
}

/// One looper with a loop of a tone, and its ways out: its channel, two
/// buses, Master.
fn tone_song(d: Delays) -> (Song, [Option<Output>; 4]) {
    let mut c = Channel::new(d, &silence());
    let samples: Vec<_> = tone(2).map(|x| [x, -0.5 * x]).collect();
    c.put(0, 2, &samples);
    let far = c.b.bus("Far").unwrap();
    let ways = [
        None,
        Some(Output::Bus(c.bus)),
        Some(Output::Bus(far)),
        Some(Output::Master),
    ];
    (c.done(), ways)
}

/// From the channel to a bus, from there to another, to Master, and from a
/// bus to the channel; and the Undo of each.
const CHANGES: [(usize, usize); 6] = [(0, 1), (1, 0), (1, 2), (2, 1), (1, 3), (3, 1)];

#[test]
fn a_changed_output_does_not_click() {
    let _g = serial();
    let (song, ways) = tone_song(NONE);
    for (from, to) in CHANGES {
        let (from_doc, to_doc) = (sent(&song.doc, 0, ways[from]), sent(&song.doc, 0, ways[to]));
        let first = with_doc(&song, from_doc);
        for sizes in BLOCKS {
            let what = format!("{from} to {to}, {sizes:?}");
            let change = Change::play(&first, &to_doc, sizes, 4 * BEAT);
            let most = largest_step(&change.heard);
            assert!(most <= SMOOTH, "{what}: a step of {most}");
        }
    }
}

#[test]
fn the_dip_is_short_and_the_loop_stays_in_time() {
    let _g = serial();
    let (song, ways) = tone_song(NONE);
    for (from, to) in CHANGES {
        let [from_song, to_song] = [from, to].map(|k| with_doc(&song, sent(&song.doc, 0, ways[k])));
        for sizes in BLOCKS {
            let what = format!("{from} to {to}, {sizes:?}");
            let change = Change::play(&from_song, &to_song.doc, sizes, 4 * BEAT);
            let Change { heard, at, taken } = &change;
            assert_eq!((*at, *taken), whole_tick(sizes, 2 * BEAT), "{what}");
            let [before, after] = [&from_song, &to_song].map(|s| s.play_for(sizes, 4 * BEAT));
            assert!(loudest(&after[*taken..]) > 0.1, "{what}");
            same(&heard[..*at], &before[..*at], &what);
            // Faded out, and silent until the change.
            assert_eq!(loudest(&heard[at + FADE..*taken]), 0.0, "{what}");
            same(&heard[taken + FADE..], &after[taken + FADE..], &what);
        }
    }
}

/// Loop 1 is on the left and changes; Loop 2 and the track are on the right.
#[test]
fn the_other_loop_and_the_live_sound_do_not_dip() {
    let _g = serial();
    let track: Vec<_> = keys().iter().map(|k| [0.0, k[0]]).collect();
    let mut c = Channel::new(NONE, &track);
    let left: Vec<_> = tone(2).map(|x| [x, 0.0]).collect();
    let right: Vec<_> = sound(5, 2).iter().map(|s| [0.0, s[0]]).collect();
    c.put(0, 2, &left);
    c.put(1, 2, &right);
    let bus = Some(Output::Bus(c.bus));
    let song = c.done();
    for other in [None, bus] {
        let song = with_doc(&song, sent(&song.doc, 1, other));
        for sizes in BLOCKS {
            let what = format!("Loop 2 to {other:?}, {sizes:?}");
            let change = Change::play(&song, &sent(&song.doc, 0, bus), sizes, 4 * BEAT);
            let want = song.play_for(sizes, 4 * BEAT);
            let side = |heard: &[[f32; 2]], k: usize| -> Vec<[f32; 2]> {
                heard.iter().map(|s| [s[k]; 2]).collect()
            };
            near(&side(&change.heard, 1), &side(&want, 1), &what);
            let dip = change.at + FADE..change.taken + 1;
            assert!(loudest(&side(&change.heard, 0)[dip]) < 0.01, "{what}");
        }
    }
}

/// Loop 2 is stopped, and is started again while Loop 1 fades out: nothing
/// waits for it, but it must not jump from one output to the other.
#[test]
fn a_loop_that_starts_while_another_fades_does_not_click() {
    let _g = serial();
    let mut c = Channel::new(NONE, &silence());
    let sides: [Vec<_>; 2] = [
        tone(2).map(|x| [x, 0.0]).collect(),
        tone(2).map(|x| [0.0, x]).collect(),
    ];
    c.put(0, 2, &sides[0]);
    c.put(1, 2, &sides[1]);
    let bus = Some(Output::Bus(c.bus));
    let song = c.done();
    let routed = sent(&sent(&song.doc, 0, bus), 1, bus);
    for (from, to) in [(&song.doc, &routed), (&routed, &song.doc)] {
        let first = with_doc(&song, from.clone());
        let mut stage = first.stage(64);
        let store = Arc::clone(&stage.stores[0].1);
        let mut sizes = [64].iter().cycle();
        stage.play(&mut sizes, BEAT);
        assert!(store.press(Press::StopLoop(LoopId::Two), 0));
        let (at, taken) = whole_tick(&[64], 2 * BEAT);
        stage.play(&mut sizes, at);
        assert_eq!(store.view().loops[1].state, LoopState::Stopped);
        assert!(loudest(&stage.heard[at - 480..]) > 0.2, "Loop 1 plays");
        stage.engine.load(to, song.seq).unwrap();
        stage.play(&mut sizes, at + 64);
        assert!(store.press(Press::Loop(LoopId::Two), 0));
        stage.play(&mut sizes, taken);
        assert_eq!(store.view().loops[1].state, LoopState::Playing);
        let right: Vec<_> = stage.heard[at..].iter().map(|s| [0.0, s[1]]).collect();
        assert_eq!(loudest(&right), 0.0, "before the change");
        stage.play(&mut sizes, 3 * BEAT);
        let right: Vec<_> = stage.heard[at..].iter().map(|s| [0.0, s[1]]).collect();
        assert!(loudest(&right) > 0.2, "it comes in");
        let most = largest_step(&stage.heard[at..]);
        assert!(most <= SMOOTH, "a step of {most}");
    }
}

/// The output changes while the looper is bypassed, which nothing waits for,
/// and the bypass goes off in the same load, in the next one, or a block
/// later. The loop comes in through the new output without a step.
#[test]
fn a_change_while_bypassed_does_not_click_when_the_looper_comes_back() {
    let _g = serial();
    let (song, ways) = tone_song(NONE);
    let slot = loop_sets(&song.doc).next().unwrap().0;
    let bypassed = |doc: &Document| {
        let mut b = Builder::from_doc(doc.clone());
        b.mixer(MixerCmd::SetBypass { slot, bypass: true }).unwrap();
        b.finish()
    };
    for (from, to) in [(0, 1), (1, 0), (1, 3)] {
        let [from, to] = [from, to].map(|k| sent(&song.doc, 0, ways[k]));
        let want = with_doc(&song, to.clone()).play_for(&[64], 3 * BEAT);
        let first = with_doc(&song, from.clone());
        let (from_off, to_off) = (bypassed(&from), bypassed(&to));
        // Bypassed for one block only, and for many.
        for blocks in [1, 100] {
            for (what, loads) in [
                ("one load", vec![vec![&to]]),
                ("two loads", vec![vec![&to_off, &to]]),
                ("a block later", vec![vec![&to_off], vec![&to]]),
            ] {
                let mut stage = first.stage(64);
                let mut sizes = [64].iter().cycle();
                let back = 2 * BEAT - 2 * BEAT % 64;
                stage.play(&mut sizes, back - 64 * blocks);
                stage.engine.load(&from_off, song.seq).unwrap();
                stage.play(&mut sizes, back);
                assert_eq!(loudest(&stage.heard[back - 64..]), 0.0, "{what}");
                let graphs = stage.engine.graphs_applied();
                let count: usize = loads.iter().map(Vec::len).sum();
                for (k, docs) in loads.iter().enumerate() {
                    for doc in docs {
                        stage.engine.load(doc, song.seq).unwrap();
                    }
                    stage.play(&mut sizes, back + 64 * (k + 1));
                }
                let taken = stage.engine.graphs_applied() - graphs;
                assert_eq!(taken, count as u64, "{what}: nothing waits");
                stage.play(&mut sizes, 3 * BEAT);
                let most = largest_step(&stage.heard[back - 64..]);
                assert!(most <= SMOOTH, "{what}, {blocks}: a step of {most}");
                // Loads between whole ticks may move it by a frame.
                let at = back + 64 * loads.len() + FADE;
                let (got, want) = (loudest(&stage.heard[at..]), loudest(&want[at..]));
                assert!((got - want).abs() < 1e-3, "{what}: {got}, not {want}");
            }
        }
    }
}

/// What the old bus still has to say is heard after the change.
#[test]
fn an_echo_on_the_old_bus_rings_out() {
    let _g = serial();
    let mut c = Channel::new(NONE, &silence());
    let echo = core_host::builtin::builtin_ref("delay").unwrap();
    c.b.insert(c.bus, echo).unwrap();
    let samples: Vec<_> = tone(2).map(|x| [x, x]).collect();
    c.put(0, 2, &samples);
    c.route(0, Some(Output::Bus(c.bus)));
    let song = c.done();
    let master = with_doc(&song, sent(&song.doc, 0, Some(Output::Master)));
    for sizes in BLOCKS {
        let change = Change::play(&song, &master.doc, sizes, FIVE);
        // All but the loop on Master is the echo.
        let alone = master.play_for(sizes, FIVE);
        let from = change.taken + FADE;
        let all = change.heard[from..].iter().zip(&alone[from..]);
        let tail: Vec<_> = all.map(|(a, b)| [a[0] - b[0], a[1] - b[1]]).collect();
        assert!(loudest(&tail[..BEAT / 2]) > 0.02, "{sizes:?}: no echo");
        assert!(largest_step(&change.heard[change.at..]) <= SMOOTH * 2.0);
    }
}

/// Loop 1 records what the track plays while the output of Loop 2 changes.
#[test]
fn a_recording_goes_on_through_a_change() {
    let _g = serial();
    let track = keys();
    let mut c = Channel::new(NONE, &track);
    c.put(1, 2, &sound(6, 2));
    let length = LoopChange::Length {
        unit: LoopUnit::Free,
        count: 0,
    };
    let slot = c.slot;
    c.b.run(Command::Looper(LooperCmd::Set {
        slot,
        loop_: 0,
        change: length,
    }))
    .unwrap();
    let bus = Some(Output::Bus(c.bus));
    let song = c.done();
    let routed = sent(&song.doc, 1, bus);
    for sizes in BLOCKS {
        let (at, _) = whole_tick(sizes, 2 * BEAT);
        // The layer, and the song's frame at which it begins.
        let layer = |to: Option<&Document>| {
            let mut stage = song.stage(*sizes.iter().max().unwrap());
            let store = Arc::clone(&stage.stores[0].1);
            let mut sizes = sizes.iter().cycle();
            let press = || store.press_for(Press::Loop(LoopId::One), 0, LoopSource::Playback);
            stage.play(&mut sizes, at - BEAT / 2);
            let begin = stage.heard.len();
            assert!(press());
            stage.play(&mut sizes, at);
            assert_eq!(store.view().loops[0].state, LoopState::Recording);
            if let Some(to) = to {
                stage.engine.load(to, song.seq).unwrap();
            }
            stage.play(&mut sizes, at + BEAT / 2);
            assert!(press());
            let (mut chunks, mut frames) = (Vec::new(), None);
            while frames.is_none() {
                let more = stage.heard.len() + 1;
                stage.play(&mut sizes, more);
                for e in store.events() {
                    if let StoreEvent::LayerDone { frames: n, .. } = e {
                        frames = Some(n as usize);
                    }
                }
                chunks.extend(store.chunks());
            }
            let mut sound = vec![[0.0; 2]; frames.unwrap()];
            for c in &chunks {
                let from = c.index as usize * CHUNK_FRAMES;
                let sides = c.chunk.left.iter().zip(&c.chunk.right);
                let Some(part) = sound.get_mut(from..) else {
                    continue;
                };
                for (s, (l, r)) in part.iter_mut().zip(sides) {
                    *s = [*l, *r];
                }
            }
            (begin, sound)
        };
        let ((begin, got), (_, want)) = (layer(Some(&routed)), layer(None));
        assert!(got.len() > BEAT - 2048, "{sizes:?}: {}", got.len());
        assert!(got == want, "{sizes:?}: not as without the change");
        // But for the join at its ends it is the track.
        let inner = FADE..got.len() - FADE;
        let heard = &track[begin..][inner.clone()];
        assert!(got[inner] == *heard, "{sizes:?}: not the input");
    }
}

/// With plug-ins that delay the whole mix may have a gap. After it the loop
/// is where it belongs.
#[test]
fn with_delaying_plug_ins_the_loop_comes_back_in_time() {
    let _g = serial();
    for d in delays().filter(|d| *d != NONE) {
        let (song, ways) = tone_song(d);
        for (from, to) in [(0, 1), (1, 0), (1, 3)] {
            let [from, to] = [from, to].map(|k| with_doc(&song, sent(&song.doc, 0, ways[k])));
            for sizes in [&[480][..], &[1, 63, 257, 1024]] {
                let what = format!("{d:?} {sizes:?}");
                let change = Change::play(&from, &to.doc, sizes, FIVE);
                let mut stage = to.stage(*sizes.iter().max().unwrap());
                stage.play(&mut sizes.iter().cycle(), FIVE);
                let later = change.taken + SR as usize;
                let want = &stage.heard[later..FIVE];
                assert!(loudest(want) > 0.1, "{what}");
                same(&change.heard[later..], want, &what);
            }
        }
    }
}
