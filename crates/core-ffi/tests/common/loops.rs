//! What the tests of the loops' outputs share: a song of one track with a
//! looper, files and all, and an engine that plays it.
#![allow(dead_code)]

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::Builder;
use core_engine::graph::{EffectNode, InsertFactory, TestInserts};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::transport::PlayState;
use core_host::PluginHost;
use core_host::builtin::looper::{LayerSound, LoopStore, looper_ref};
use core_host::shelf::ShelfFactory;
use core_media::caf::{CafWriter, WriteMode};
use core_media::loops::read_layer;
use core_media::stream::{DiskMode, MediaFile};
use core_model::command::looper::{LoopChange, LooperCmd, NewLoop};
use core_model::command::{Command, LaneCmd, MixerCmd, NewMedia, RoutingCmd, SettingsCmd};
use core_model::document::Document;
use core_model::event::Fade;
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{AnyId, PluginInstanceId, SeqId, StripId};
use core_model::looper::{LoopUnit, loop_sets};
use core_model::mixer::{Output, PluginRef, PluginSlot, StripKind};
use core_model::time::Tick;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::{BounceSettingsRow, set_bounce_settings};

static SERIAL: Mutex<()> = Mutex::new(());

pub fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(None);
    reset_host();
    set_bounce_settings(BounceSettingsRow {
        tail_cap_ms: 10_000,
    });
    g
}

pub const SR: u32 = 48_000;

/// A beat at 120 BPM and [`SR`].
pub const BEAT: usize = 24_000;

/// What is compared: five seconds.
pub const HEARD: usize = 5 * SR as usize;

/// The song's own file: four bars.
pub const SONG: usize = 16 * BEAT;

/// Never the same twice, at −14 dB. Without functions that differ from one
/// machine to another.
pub fn noise(seed: u64) -> impl Fn(usize) -> f32 {
    move |i| {
        let mut x = (i as u64 ^ (seed << 40)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((x >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * 0.2
    }
}

/// Writes a stereo file; the hash the song keeps of it.
pub fn write(pkg: &Path, path: &str, samples: &[[f32; 2]]) -> String {
    let path = pkg.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mode = WriteMode::Normal;
    let mut w = CafWriter::create(&path, SR, 2, BitDepth::Float32, mode).unwrap();
    w.write(samples.as_flattened()).unwrap();
    w.finish().unwrap().content_hash
}

/// The app's processors, and the test plug-ins beside them.
pub struct Both(pub ShelfFactory, pub TestInserts);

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

pub struct Song {
    pub doc: Document,
    pub seq: SeqId,
    pub pkg: PathBuf,
    pub _dir: tempfile::TempDir,
}

/// Puts a layer of noise on a loop, `beats` beats of it from beat `offset`.
pub fn layer(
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
pub fn layer_of(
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
pub fn one_track(sound: &[[f32; 2]]) -> (Builder, SeqId, StripId, PathBuf, tempfile::TempDir) {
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
pub fn keys() -> Vec<[f32; 2]> {
    let keys = noise(99);
    (0..SONG).map(|i| [keys(i) * 0.5, keys(i + 7)]).collect()
}

/// An engine that has a song, and plays it.
pub struct Stage<'a> {
    pub song: &'a Song,
    pub engine: Engine,
    pub out: OfflineBackend,
    pub stores: Vec<(PluginInstanceId, Arc<LoopStore>)>,
    pub heard: Vec<[f32; 2]>,
    pub until: Instant,
    pub _host: PluginHost,
}

impl Stage<'_> {
    /// Plays blocks of `sizes` in turn until so many frames were given.
    pub fn play(&mut self, sizes: &mut dyn Iterator<Item = &u32>, frames: usize) {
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
    pub fn show(&self, doc: &Document) {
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
    pub fn play(&self, sizes: &[u32]) -> Vec<[f32; 2]> {
        self.play_for(sizes, HEARD)
    }

    /// The same for so many frames.
    pub fn play_for(&self, sizes: &[u32], frames: usize) -> Vec<[f32; 2]> {
        let mut stage = self.stage(*sizes.iter().max().unwrap());
        let late = stage.engine.latency_frames() as usize;
        stage.play(&mut sizes.iter().cycle(), late + frames);
        let mut heard = stage.heard;
        heard.drain(..late);
        heard.truncate(frames);
        heard
    }

    /// An engine for blocks of up to `max` that has just been told to play.
    pub fn stage(&self, max: u32) -> Stage<'_> {
        let mut stage = self.ready(max);
        stage.engine.play().unwrap();
        stage
    }

    /// One that is stopped at bar 1, with its loops ready.
    pub fn ready(&self, max: u32) -> Stage<'_> {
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
            until: Instant::now() + crate::common::wait_limit(),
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
        stage
    }

    /// The same song with its loopers bypassed.
    pub fn without_loops(mut self) -> Song {
        let mut b = Builder::from_doc(self.doc.clone());
        for (slot, _) in loop_sets(&self.doc) {
            b.mixer(MixerCmd::SetBypass { slot, bypass: true }).unwrap();
        }
        self.doc = b.finish();
        self
    }
}

pub fn loudest(a: &[[f32; 2]]) -> f32 {
    a.as_flattened().iter().fold(0.0, |m, x| m.max(x.abs()))
}

/// FNV-1a over the bits of every sample, in order.
pub fn hash(sound: &[[f32; 2]]) -> u64 {
    let bytes = sound.as_flattened().iter().flat_map(|x| {
        assert!(x.is_finite());
        x.to_bits().to_le_bytes()
    });
    bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub const BLOCKS: [&[u32]; 4] = [&[64], &[480], &[1024], &[1, 63, 257, 1024]];

/// What the tests below hear: five beats.
pub const FIVE: usize = 5 * BEAT;

/// A region comes in over 5 ms at the start of the song; a loop does not.
pub const FADE: usize = 240;

/// Where plug-ins are that delay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Delays {
    pub before: bool,
    pub after: bool,
    pub on_bus: bool,
}

pub const NONE: Delays = Delays {
    before: false,
    after: false,
    on_bus: false,
};

/// All eight combinations.
pub fn delays() -> impl Iterator<Item = Delays> {
    (0..8).map(|i| Delays {
        before: i & 1 != 0,
        after: i & 2 != 0,
        on_bus: i & 4 != 0,
    })
}

/// A track with a looper on its channel, and a bus that nothing goes to.
pub struct Channel {
    pub b: Builder,
    pub seq: SeqId,
    pub strip: StripId,
    pub slot: PluginInstanceId,
    pub bus: StripId,
    pub pkg: PathBuf,
    pub dir: tempfile::TempDir,
}

impl Channel {
    /// The track plays `sound`. `late` is the plug-in that delays.
    pub fn with(d: Delays, late: &PluginRef, sound: &[[f32; 2]]) -> Channel {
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
    pub fn new(d: Delays, sound: &[[f32; 2]]) -> Channel {
        Channel::with(d, &TestInserts::plugin("latency=480"), sound)
    }

    /// Loop `loop_` is `samples`, so many beats from the song's start.
    pub fn put(&mut self, loop_: u8, beats: u32, samples: &[[f32; 2]]) {
        let at = (self.slot, self.seq);
        let frames = samples.len() as f64;
        let (b, pkg) = (&mut self.b, &self.pkg);
        layer_of(b, pkg, at, loop_, (Some(beats), 0.0), frames, samples);
    }

    pub fn route(&mut self, loop_: u8, output: Option<Output>) {
        let (slot, change) = (self.slot, LoopChange::Output(output));
        let cmd = LooperCmd::Set {
            slot,
            loop_,
            change,
        };
        self.b.run(Command::Looper(cmd)).unwrap();
    }

    pub fn output(&mut self, strip: StripId, output: Output) {
        let cmd = MixerCmd::SetOutput { strip, output };
        self.b.mixer(cmd).unwrap();
    }

    pub fn gain(&mut self, strip: StripId, gain_db: f64) {
        self.b.mixer(MixerCmd::SetGain { strip, gain_db }).unwrap();
    }

    /// Another track, which plays `samples` once into `bus`, on a channel at
    /// 0 dB and centred.
    pub fn track(&mut self, samples: &[[f32; 2]], bus: StripId) {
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

    pub fn done(self) -> Song {
        Song {
            doc: self.b.finish(),
            seq: self.seq,
            pkg: self.pkg,
            _dir: self.dir,
        }
    }
}

/// `beats` beats of noise, its sides unlike.
pub fn sound(seed: u64, beats: usize) -> Vec<[f32; 2]> {
    let sound = noise(seed);
    let both = |i| [sound(i), -0.5 * sound(i)];
    (0..beats * BEAT).map(both).collect()
}

pub fn silence() -> Vec<[f32; 2]> {
    vec![[0.0; 2]; SONG]
}

/// No sample is off by more than 1e-6, and there is something to hear in
/// every beat.
#[track_caller]
pub fn near(got: &[[f32; 2]], want: &[[f32; 2]], what: &str) {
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
