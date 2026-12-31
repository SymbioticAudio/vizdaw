//! An output for each loop: what must not change (loop outputs, Task 2).
//!
//! The song here has loops on their own channel only. What the main output
//! gives, to the last bit, was written down from the engine as it was before
//! loops had outputs, on Linux and on macOS.
//!
//! One test at a time, in a process of its own: the plug-in host is
//! process-wide.

mod common;

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::{EffectNode, InsertFactory, TestInserts};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::transport::PlayState;
use core_host::PluginHost;
use core_host::builtin::looper::{LayerSound, looper_ref};
use core_host::shelf::ShelfFactory;
use core_media::caf::{CafWriter, WriteMode};
use core_media::loops::read_layer;
use core_media::stream::{DiskMode, MediaFile};
use core_model::automation::AutomationTarget;
use core_model::command::looper::{LoopChange, LooperCmd, NewLoop};
use core_model::command::{Command, MixerCmd, NewMedia, SettingsCmd};
use core_model::document::Document;
use core_model::event::{EventBody, Fade};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{PluginInstanceId, SeqId, StripId};
use core_model::looper::{LoopUnit, loop_sets};
use core_model::mixer::{AuxSend, Output, PluginSlot, StripKind};
use core_model::time::Tick;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
    let seed = slot.0 * 2 + u64::from(loop_);
    let path = format!("Media/Loops/{seed}.caf");
    let sound = noise(seed);
    let count = frames.round() as usize;
    let samples: Vec<_> = (0..count).map(|i| [sound(i), -0.5 * sound(i)]).collect();
    let content_hash = write(pkg, &path, &samples);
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

/// A track with a file, a looper with two uneven loops, one reversed and one
/// at half speed, two later effects, a send, and a mute that is automated.
/// The send feeds a bus with a looper of its own.
fn song(late: Late) -> Song {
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
    let m = b.media("Media/keys.caf", SONG as u64, 2).unwrap();
    let none = Fade::default();
    b.region(seq, lane, 0, m, 0, SONG as u64, 0.0, none, none)
        .unwrap();
    let keys = noise(99);
    let keys: Vec<_> = (0..SONG).map(|i| [keys(i) * 0.5, keys(i + 7)]).collect();
    write(&pkg, "Media/keys.caf", &keys);
    let strip = {
        let mixer = b.doc().mixer();
        let track = |s: &&StripId| {
            let strip = mixer.strip(**s).unwrap();
            matches!(strip.kind, StripKind::AudioPath(_))
        };
        *mixer.order().iter().find(track).unwrap()
    };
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

impl Song {
    /// What the main output gives from bar 1, in blocks of `sizes` in turn.
    fn play(&self, sizes: &[u32]) -> Vec<[f32; 2]> {
        let rate = f64::from(SR);
        let max = *sizes.iter().max().unwrap();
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
        let mut stores = Vec::new();
        for (slot, set) in loop_sets(&self.doc) {
            let store = host.looper(slot).unwrap();
            store.show(set, &|m| {
                let path = self.pkg.join(&self.doc.media().get(&m)?.path);
                Some(LayerSound::new(&read_layer(&path).ok()?))
            });
            stores.push(store);
        }
        // Stopped, until they are ready.
        let until = Instant::now() + common::wait_limit();
        for _ in 0..4 {
            while stores.iter().any(|s| s.view().loading != [false; 2]) {
                assert!(Instant::now() < until, "the loops are not ready");
                stores.iter().for_each(|s| drop(s.events()));
                out.block(max);
                std::thread::yield_now();
            }
            out.block(max);
        }
        engine.play().unwrap();
        let late = engine.latency_frames() as usize;
        let mut heard = Vec::new();
        let mut sizes = sizes.iter().cycle();
        while heard.len() < late + HEARD {
            engine.streamer().service();
            let n = *sizes.next().unwrap();
            out.block(n);
            if !heard.is_empty() || engine.state() != PlayState::Stopped {
                let (l, r) = out.output(n);
                heard.extend(l.iter().zip(r).map(|(l, r)| [*l, *r]));
            }
            assert!(Instant::now() < until, "it does not play");
        }
        heard.drain(..late);
        heard.truncate(HEARD);
        heard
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
    let loudest = |a: &[[f32; 2]]| a.as_flattened().iter().fold(0.0f32, |m, x| m.max(x.abs()));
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
