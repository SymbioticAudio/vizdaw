//! Bounces, stems and exports of a song with loops (looper plan Task 14).
//!
//! What a bounce gives is compared with Play from the start: an engine of
//! the test's own that plays the song as the app does, with the loops shown
//! to its loopers as the session shows them.
//!
//! One test at a time: the engine host and the bounce settings are
//! process-wide.

mod common;

use core_dsp::looper::{LoopId, LoopState, Press};
use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{Builder, Q};
use core_engine::offline::{FakeInput, OfflineBackend, OfflineSinks};
use core_engine::transport::PlayState;
use core_host::PluginHost;
use core_host::builtin::looper::{LayerSound, looper_ref};
use core_media::caf::{CafWriter, WriteMode};
use core_media::loops::read_layer;
use core_media::stream::{DiskMode, MediaFile};
use core_model::command::looper::{LoopChange, LooperCmd, NewLoop};
use core_model::command::{
    Command, GroupCmd, LaneCmd, MixerCmd, NewMedia, SequenceCmd, SettingsCmd,
};
use core_model::document::Document;
use core_model::event::Fade;
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{AnyId, PluginInstanceId, SeqId, StripId};
use core_model::lane::{InputChannels, LaneInput, MonitorMode};
use core_model::looper::{LoopStopAt, LoopUnit, loop_sets};
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::mixer::{Output, StripKind, Swatch};
use core_model::time::Tick;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::aaf::{AafDepthRow, AafExportRequestRow, AafFpsRow, AafStereoRow};
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::for_daw::ForDawRequestRow;
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::interchange::{ClipExportRequestRow, ReportKindRow, ReportRow};
use vizdaw_ffi::{
    BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSettingsRow, BounceSourceRow,
    ContainerRow, JobRow, JobStateRow, Session, SmfExportRequestRow, VizError, set_bounce_settings,
};

static SERIAL: Mutex<()> = Mutex::new(());

/// The longest tail: far more than any song here has.
const TAIL_MS: u32 = 10_000;

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(None);
    reset_host();
    set_bounce_settings(BounceSettingsRow {
        tail_cap_ms: TAIL_MS,
    });
    g
}

const SR: u32 = 48_000;
/// A beat at 120 BPM and [`SR`].
const BEAT: usize = 24_000;
/// The songs are four bars at 120 BPM long, unless they say otherwise.
const SONG: usize = 16 * BEAT;
/// 5 ms at [`SR`].
const FADE: usize = 240;

/// Never the same twice, at −14 dB.
fn noise(seed: u64) -> impl Fn(usize) -> f32 {
    move |i| {
        let mut x = (i as u64 ^ (seed << 40)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((x >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * 0.2
    }
}

/// A song being built, and the files it needs.
struct Song {
    b: Builder,
    seq: SeqId,
    /// The strip of its one track, which plays a file through the song.
    strip: StripId,
    /// Their paths in the song folder.
    files: Vec<String>,
    dir: tempfile::TempDir,
}

/// Writes a stereo file into the song folder `pkg`; the hash the song keeps
/// of it.
fn write(pkg: &Path, path: &str, rate: u32, samples: &[[f32; 2]]) -> String {
    let path = pkg.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mode = WriteMode::Normal;
    let mut w = CafWriter::create(&path, rate, 2, BitDepth::Float32, mode).unwrap();
    w.write(samples.as_flattened()).unwrap();
    w.finish().unwrap().content_hash
}

/// A loop's first layer.
#[derive(Clone, Copy)]
struct Made {
    unit: LoopUnit,
    beats: Option<u32>,
    frames: f64,
    rate: u32,
    offset: f64,
}

impl Made {
    /// `n` beats at 120 BPM, begun `offset` beats into the bar.
    fn beats(n: u32, offset: f64) -> Made {
        Made {
            unit: LoopUnit::Beats,
            beats: Some(n),
            frames: f64::from(n) * BEAT as f64,
            rate: SR,
            offset,
        }
    }

    fn bars(n: u32) -> Made {
        Made {
            unit: LoopUnit::Bars,
            ..Made::beats(4 * n, 0.0)
        }
    }

    /// A free loop of so many frames.
    fn free(frames: f64, offset: f64) -> Made {
        Made {
            unit: LoopUnit::Free,
            beats: None,
            frames,
            ..Made::beats(1, offset)
        }
    }
}

impl Song {
    fn new() -> Song {
        Song::with(0, |_, _| ())
    }

    /// With a pickup of so many ticks; `first` runs before the track's file is
    /// put in.
    fn with(pickup: i64, first: impl FnOnce(&mut Builder, SeqId)) -> Song {
        let dir = tempfile::tempdir().unwrap();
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
        if pickup > 0 {
            b.run(Command::Sequence(SequenceCmd::SetStartOffset {
                seq,
                offset: Tick(pickup),
            }))
            .unwrap();
        }
        first(&mut b, seq);
        let m = b.media("Media/keys.caf", SONG as u64, 2).unwrap();
        let none = Fade::default();
        b.region(seq, lane, 0, m, 0, SONG as u64, 0.0, none, none)
            .unwrap();
        let order = b.doc().mixer().order().clone();
        let track = |s: &&StripId| {
            let strip = b.doc().mixer().strip(**s).unwrap();
            matches!(strip.kind, StripKind::AudioPath(_))
        };
        let strip = *order.iter().find(track).unwrap();
        let keys = noise(99);
        let keys: Vec<_> = (0..SONG).map(|i| [keys(i) * 0.1; 2]).collect();
        write(&dir.path().join("P.vizdaw"), "Media/keys.caf", SR, &keys);
        Song {
            b,
            seq,
            strip,
            files: vec!["Media/keys.caf".into()],
            dir,
        }
    }

    fn master(&self) -> StripId {
        self.b.doc().mixer().master()
    }

    fn looper(&mut self, strip: StripId) -> PluginInstanceId {
        self.b.insert(strip, looper_ref()).unwrap()
    }

    fn edit(&mut self, cmd: LooperCmd) {
        self.b.run(Command::Looper(cmd)).unwrap();
    }

    fn change(&mut self, slot: PluginInstanceId, loop_: u8, change: LoopChange) {
        self.edit(LooperCmd::Set {
            slot,
            loop_,
            change,
        });
    }

    fn options(&mut self, slot: PluginInstanceId, take_turns: bool, with_song: bool) {
        self.edit(LooperCmd::SetOptions {
            slot,
            take_turns,
            stop_at: LoopStopAt::LoopEnd,
            with_song,
        });
    }

    /// Puts a layer of `sound` on a loop: its first, or one more.
    fn layer(
        &mut self,
        slot: PluginInstanceId,
        loop_: u8,
        made: Made,
        (speed, reversed): (f32, bool),
        sound: impl Fn(usize) -> f32,
    ) {
        let seq = self.seq;
        self.layer_in(seq, slot, loop_, made, (speed, reversed), sound);
    }

    fn layer_in(
        &mut self,
        seq: SeqId,
        slot: PluginInstanceId,
        loop_: u8,
        made: Made,
        (speed, reversed): (f32, bool),
        sound: impl Fn(usize) -> f32,
    ) {
        let n = self.files.len();
        let path = format!("Media/Loops/Loop {} {n}.caf", loop_ + 1);
        let frames = (made.frames * f64::from(speed)).round() as usize;
        let both = |i| [sound(i), -0.5 * sound(i)];
        let samples: Vec<[f32; 2]> = (0..frames).map(both).collect();
        let content_hash = write(
            &self.dir.path().join("P.vizdaw"),
            &path,
            made.rate,
            &samples,
        );
        self.edit(LooperCmd::AddLayer {
            slot,
            seq,
            loop_,
            media: NewMedia {
                path: path.clone(),
                sample_rate: made.rate,
                channels: 2,
                length_frames: frames as u64,
                content_hash,
                name: format!("Loop {} {n}", loop_ + 1),
            },
            row: NewLoop {
                unit: made.unit,
                count: 0,
                beats: made.beats,
                frames_exact: made.frames,
                rate: f64::from(made.rate),
                bpm: 120.0,
                beats_per_bar: 4,
                offset_beats: made.offset,
                on: true,
                speed,
                reversed,
            },
        });
        self.files.push(path);
    }

    /// A plain layer of noise.
    fn plain(&mut self, slot: PluginInstanceId, loop_: u8, made: Made) {
        let seed = self.files.len() as u64;
        self.layer(slot, loop_, made, (1.0, false), noise(seed));
    }

    /// A track that listens to its input: the engine runs, so the looper
    /// takes presses.
    fn listen(&mut self) {
        let (seq, mic) = (self.seq, self.b.lane(self.seq, "Mic", None).unwrap());
        let channels = InputChannels::Mono(0);
        let input = LaneInput::Audio {
            channels,
            return_of: None,
        };
        for cmd in [
            LaneCmd::SetInput {
                seq,
                lane: mic,
                input: Some(input),
            },
            LaneCmd::SetMonitor {
                seq,
                lane: mic,
                monitor: MonitorMode::Input,
            },
        ] {
            self.b.run(Command::Lane(cmd)).unwrap();
        }
    }

    /// Saves it and opens it.
    fn open(self) -> Open {
        let dir = self.dir;
        let pkg = dir.path().join("P.vizdaw");
        let doc = self.b.finish();
        core_model::file::save(&doc, &pkg).unwrap();
        let s = Session::open(pkg.display().to_string()).unwrap();
        s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
        let out = dir.path().join("out");
        std::fs::create_dir(&out).unwrap();
        Open {
            dir,
            pkg,
            out,
            s,
            doc,
            seq: self.seq,
        }
    }
}

struct Open {
    dir: tempfile::TempDir,
    pkg: PathBuf,
    /// Where files go.
    out: PathBuf,
    s: Arc<Session>,
    doc: Document,
    seq: SeqId,
}

fn wait_job(s: &Session, id: u64) -> JobRow {
    let until = Instant::now() + common::wait_limit();
    loop {
        s.idle().unwrap();
        let j = s.job(id).unwrap();
        if j.state != JobStateRow::Running {
            s.idle().unwrap();
            return j;
        }
        assert!(Instant::now() < until, "job {id} still running");
        std::thread::yield_now();
    }
}

/// The frames of a float WAV.
fn read_wav(p: &Path) -> Vec<[f32; 2]> {
    let b = std::fs::read(p).unwrap();
    assert_eq!(&b[0..4], b"RIFF");
    let mut at = 12;
    while at + 8 <= b.len() {
        let n = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
        if &b[at..at + 4] == b"data" {
            let f = |c: &[u8]| f32::from_le_bytes(c.try_into().unwrap());
            let frames = b[at + 8..at + 8 + n].chunks_exact(8);
            return frames.map(|c| [f(&c[..4]), f(&c[4..])]).collect();
        }
        at += 8 + n + (n & 1);
    }
    panic!("no data in {}", p.display());
}

fn loudest(x: &[[f32; 2]]) -> f32 {
    x.as_flattened().iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// The two are the same, sample for sample.
#[track_caller]
fn same(got: &[[f32; 2]], want: &[[f32; 2]], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: the length");
    if let Some(i) = (0..got.len()).find(|&i| got[i] != want[i]) {
        let off = |(g, w): (&[f32; 2], &[f32; 2])| (g[0] - w[0]).abs().max((g[1] - w[1]).abs());
        let most = got.iter().zip(want).map(off).fold(0.0, f32::max);
        let n = got.iter().zip(want).filter(|(g, w)| g != w).count();
        panic!(
            "{what}: {n} frames differ, the first is {i}: {:?} and not {:?}; by {most} at most",
            got[i], want[i]
        );
    }
}

impl Open {
    /// Presses as soon as the looper takes it. A press is refused, and does
    /// nothing, while plug-ins load and no block of the device has come yet.
    #[track_caller]
    fn press(&self, slot: PluginInstanceId, press: Press) {
        let until = Instant::now() + common::wait_limit();
        loop {
            match self.s.looper_press(slot.0, press, 0) {
                Err(VizError::Busy { message })
                    if (message == "The looper is not ready yet."
                        || message == "The song's plug-ins are still loading.")
                        && Instant::now() < until =>
                {
                    self.s.idle().unwrap();
                }
                done => return done.unwrap(),
            }
        }
    }

    fn mix(&self) -> BounceRequestRow {
        BounceRequestRow {
            seq: self.seq.0,
            source: BounceSourceRow::Mix,
            range: BounceRangeRow::Song,
            container: ContainerRow::Wav,
            depth: BitDepthRow::Float32,
            rate: SR,
            dither: false,
            path: Some(self.out.join("mix.wav").display().to_string()),
            add_to_project: false,
            replace: true,
            loudness: None,
        }
    }

    /// Bounces, without a word to say about it.
    #[track_caller]
    fn bounce(&self, req: BounceRequestRow) -> Vec<Vec<[f32; 2]>> {
        let (files, problems) = self.bounce_says(req);
        assert_eq!(problems, Vec::<String>::new());
        files
    }

    #[track_caller]
    fn bounce_says(&self, req: BounceRequestRow) -> (Vec<Vec<[f32; 2]>>, Vec<String>) {
        let j = wait_job(&self.s, self.s.bounce(req).unwrap());
        assert_eq!(j.state, JobStateRow::Done, "{j:?}");
        let files = self.s.bounce_result(j.id).unwrap().unwrap().files;
        let read = files.iter().map(|f| read_wav(Path::new(&f.path)));
        (read.collect(), j.problems)
    }

    fn mix_down(&self) -> Vec<[f32; 2]> {
        self.bounce(self.mix()).remove(0)
    }

    /// Post-fader stems of `strips` over the song.
    fn stems(&self, strips: &[StripId]) -> BounceRequestRow {
        BounceRequestRow {
            source: BounceSourceRow::Stems {
                strips: strips.iter().map(|s| s.0).collect(),
            },
            path: Some(self.out.display().to_string()),
            ..self.mix()
        }
    }

    fn warning(&self, req: BounceRequestRow) -> Option<String> {
        self.s.bounce_check(req).unwrap().warning
    }

    /// Play from bar 1: the first `frames` that the main output gives.
    /// The loopers hold the song's loops as its session shows them.
    fn play(&self, block: u32, frames: usize) -> Vec<[f32; 2]> {
        let rate = f64::from(SR);
        let mut host = PluginHost::new(rate, block).unwrap();
        host.sync(&self.doc);
        host.wait_ready(Duration::from_secs(30));
        let mut cfg = EngineConfig::new(rate);
        cfg.max_frames = block;
        cfg.disk = DiskMode::Manual;
        let sinks = Box::new(OfflineSinks::new(1 << 16));
        let (mut engine, renderer) = Engine::new(cfg, sinks).unwrap();
        engine.set_insert_factory(Box::new(host.factory()));
        let file = |m: &core_model::document::MediaItem| MediaFile {
            id: m.id,
            path: self.pkg.join(&m.path),
        };
        engine.set_media(self.doc.media().values().map(file).collect());
        engine.load(&self.doc, self.seq).unwrap();
        engine.set_loop(false).unwrap();
        engine.locate_tick(Tick(0)).unwrap();
        let mut out = OfflineBackend::new(rate, block);
        out.start(renderer).unwrap();
        let mut stores = Vec::new();
        for (slot, set) in loop_sets(&self.doc).filter(|(_, s)| s.with_song) {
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
                out.block(block);
                std::thread::yield_now();
            }
            out.block(block);
        }
        engine.play().unwrap();
        // A bounce begins with what is heard first.
        let late = engine.latency_frames() as usize;
        let mut heard = Vec::new();
        while heard.len() < late + frames {
            engine.streamer().service();
            out.block(block);
            if !heard.is_empty() || engine.state() != PlayState::Stopped {
                let (l, r) = out.output(block);
                heard.extend(l.iter().zip(r).map(|(l, r)| [*l, *r]));
            }
            assert!(Instant::now() < until, "it does not play");
        }
        heard.drain(..late);
        heard.truncate(frames);
        heard
    }
}

// ---- What a bounce plays ----

/// A bounce of the whole song is Play from the start, and the loops are in
/// it.
#[track_caller]
fn equals_play(song: Song, what: &str) {
    let x = song.open();
    let got = x.mix_down();
    let frames = got.len();
    assert!(frames >= SONG, "{what}: {frames}");
    // Another block than the bounce's, and no divisor of it.
    let want = x.play(480, frames);
    // The loops are heard: without them it is another sound.
    let dry = x.without_loops(frames);
    let off = |(a, b): (&[f32; 2], &[f32; 2])| (a[0] - b[0]).abs();
    for (i, part) in want[..SONG].chunks(BEAT).enumerate() {
        let from = i * BEAT;
        let most = part.iter().zip(&dry[from..]).map(off).fold(0.0, f32::max);
        assert!(most > 0.01, "{what}: no loop in beat {i}");
    }
    same(&got, &want, what);
    x.s.close().unwrap();
    drop(x.dir);
}

#[test]
fn a_bounce_equals_play_from_the_start() {
    let _g = serial();
    // Bars, beside 3 beats that began on the second beat.
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, 0, Made::bars(1));
    a.plain(slot, 1, Made::beats(3, 1.0));
    equals_play(a, "bars and beats");
    // Free, of a length that is not whole, on the main output.
    let mut a = Song::new();
    let slot = a.looper(a.master());
    a.plain(slot, 0, Made::free(31_234.0, 0.731));
    a.plain(slot, 1, Made::beats(5, -2.0));
    equals_play(a, "free and beats");
}

#[test]
fn a_bounce_has_the_loops_switches_levels_and_layers() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    let one = Made::beats(2, 0.0);
    a.plain(slot, 0, one);
    // Played over it at half speed, then over it reversed, then undone.
    a.layer(slot, 0, one, (2.0, false), noise(41));
    a.layer(slot, 0, one, (1.0, true), noise(42));
    a.layer(slot, 0, one, (1.0, false), noise(43));
    a.edit(LooperCmd::ShowLayers {
        slot,
        loop_: 0,
        shown: 3,
    });
    a.change(slot, 0, LoopChange::Half(true));
    a.change(slot, 0, LoopChange::Reverse(true));
    a.change(slot, 0, LoopChange::Level(-3.5));
    a.plain(slot, 1, Made::free(10_007.0, 3.2));
    a.change(slot, 1, LoopChange::Reverse(true));
    a.change(slot, 1, LoopChange::Level(1.5));
    equals_play(a, "switches");
}

#[test]
fn a_bounce_plays_a_looper_on_a_bus() {
    let _g = serial();
    let mut a = Song::new();
    let bus = a.b.bus("Drums").unwrap();
    let strip = a.strip;
    a.b.mixer(MixerCmd::SetOutput {
        strip,
        output: Output::Bus(bus),
    })
    .unwrap();
    let slot = a.looper(bus);
    a.plain(slot, 0, Made::beats(3, 0.0));
    equals_play(a, "on a bus");
}

/// A plug-in that delays: on the looper's strip before it, on another, and
/// on both sides of a bus.
#[test]
fn a_bounce_has_the_loops_on_the_beat_behind_a_plug_in_that_delays() {
    let _g = serial();
    let limiter = || core_host::builtin::builtin_ref("limiter").unwrap();
    for (before, elsewhere, on_bus) in [
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ] {
        let mut a = Song::new();
        let strip = a.strip;
        if before {
            a.b.insert(strip, limiter()).unwrap();
        }
        let bus = a.b.bus("Drums").unwrap();
        if elsewhere {
            a.b.insert(bus, limiter()).unwrap();
        }
        let mut place = strip;
        if on_bus {
            let output = Output::Bus(bus);
            a.b.mixer(MixerCmd::SetOutput { strip, output }).unwrap();
            place = bus;
        }
        let slot = a.looper(place);
        a.plain(slot, 0, Made::bars(1));
        a.plain(slot, 1, Made::free(31_234.0, 0.731));
        equals_play(a, &format!("{before} {elsewhere} {on_bus}"));
    }
}

/// The loop is where the song's own file is, frame for frame, though a
/// plug-in before the looper delays both.
#[test]
fn a_loop_behind_a_plug_in_that_delays_starts_with_the_song() {
    let _g = serial();
    let first = |delays: bool| {
        let mut a = Song::new();
        if delays {
            let limiter = core_host::builtin::builtin_ref("limiter").unwrap();
            a.b.insert(a.strip, limiter).unwrap();
        }
        let slot = a.looper(a.strip);
        a.plain(slot, 0, Made::bars(1));
        let x = a.open();
        let got = x.mix_down();
        let dry = x.without_loops(got.len());
        let off = got.iter().zip(&dry);
        let loops: Vec<f32> = off.map(|(a, b)| a[0] - b[0]).collect();
        x.s.close().unwrap();
        loops
    };
    let (want, got) = (first(false), first(true));
    for (i, (g, w)) in got[..SONG].iter().zip(&want).enumerate() {
        assert!((g - w).abs() < 1e-5, "{i}: {g}, not {w}");
    }
}

#[test]
fn a_bounce_plays_what_play_starts_when_loops_take_turns() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, 0, Made::beats(2, 0.0));
    a.plain(slot, 1, Made::beats(3, 0.0));
    a.options(slot, true, true);
    equals_play(a, "take turns");
}

/// Loops made at another rate: as they are heard, and that is what was
/// played, within −90 dB.
#[test]
fn a_bounce_converts_loops_of_another_rate() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.master());
    // A second, and three quarters of one, with whole turns of a tone.
    let tone = |hz: f64, rate: f64| {
        move |i: usize| (0.2 * (std::f64::consts::TAU * hz * i as f64 / rate).sin()) as f32
    };
    let made = Made {
        frames: 44_100.0,
        rate: 44_100,
        ..Made::beats(2, 0.0)
    };
    a.layer(slot, 0, made, (1.0, false), tone(441.0, 44_100.0));
    let made = Made {
        frames: 72_000.0,
        rate: 96_000,
        unit: LoopUnit::Free,
        beats: None,
        offset: 0.0,
    };
    a.layer(slot, 1, made, (1.0, false), tone(1_000.0, 96_000.0));
    let x = a.open();
    let got = x.mix_down();
    same(&got, &x.play(480, got.len()), "at another rate");
    // The track alone, with whatever its own file's edges do.
    let track = x.without_loops(got.len());
    let (one, two) = (tone(441.0, 48_000.0), tone(1_000.0, 48_000.0));
    // The loops come in over 5 ms, and the tail is none of the song.
    for (i, got) in got[..SONG].iter().enumerate().skip(FADE) {
        let want = one(i) + two(i) + track[i][0];
        assert!((got[0] - want).abs() < 3e-5, "{i}: {} not {want}", got[0]);
    }
    x.s.close().unwrap();
}

impl Open {
    /// [`Open::play`] with every looper bypassed.
    fn without_loops(&self, frames: usize) -> Vec<[f32; 2]> {
        let mut b = Builder::from_doc(self.doc.clone());
        let slots: Vec<_> = loop_sets(&self.doc).map(|(id, _)| id).collect();
        for slot in slots {
            b.mixer(MixerCmd::SetBypass { slot, bypass: true }).unwrap();
        }
        let dry = Open {
            doc: b.finish(),
            s: Arc::clone(&self.s),
            dir: tempfile::tempdir().unwrap(),
            pkg: self.pkg.clone(),
            out: self.out.clone(),
            seq: self.seq,
        };
        dry.play(480, frames)
    }
}

#[test]
fn the_loop_stops_at_the_end_of_the_song() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    // In the middle of a round there, and set to stop at the loop's end.
    a.plain(slot, 0, Made::beats(7, 0.0));
    a.options(slot, false, true);
    let x = a.open();
    let got = x.mix_down();
    assert!(loudest(&got[SONG - BEAT..SONG - BEAT / 2]) > 0.05);
    // Only its fade comes after: no tail was run to its cap.
    assert!(got.len() <= SONG + FADE, "{} after it", got.len() - SONG);
    x.s.close().unwrap();
}

/// The tempo rises through the song's first two bars, and its meter is 7/8
/// and then 3/4.
fn ramp_and_meters(b: &mut Builder, seq: SeqId) {
    b.tempo(seq, &[(0, 90, true), (7 * Q, 140, false)]).unwrap();
    let entry = |tick, num, den| MeterEntry {
        tick: Tick(tick),
        meter: Meter { num, den },
        key: KeySig::default(),
    };
    // Two bars of 7/8 are 7 quarter notes.
    let meter = MeterMap::new(vec![entry(0, 7, 8), entry(7 * Q, 3, 4)]).unwrap();
    b.run(Command::Sequence(SequenceCmd::SetMeter { seq, meter }))
        .unwrap();
}

/// Loops that begin on the bar, off it, and in no whole number of beats.
fn put_loops(a: &mut Song) {
    let slot = a.looper(a.strip);
    a.plain(slot, 0, Made::beats(3, 1.0));
    a.plain(slot, 1, Made::free(17_771.0, 0.377));
    let slot = a.looper(a.master());
    a.plain(slot, 0, Made::bars(1));
}

#[test]
fn a_bounce_follows_a_tempo_ramp_and_other_meters() {
    let _g = serial();
    let mut a = Song::with(0, ramp_and_meters);
    put_loops(&mut a);
    equals_play(a, "a ramp, 7/8 and 3/4");
}

/// After its fade a range is what is heard there live, on from bar 1.
#[test]
fn a_range_is_what_live_play_gives_there() {
    let _g = serial();
    let mut a = Song::with(0, ramp_and_meters);
    put_loops(&mut a);
    let x = a.open();
    let live = x.play(333, SONG);
    let tempo = &x.doc.sequence(x.seq).unwrap().tempo;
    let table = core_engine::schedule::TempoTable::build(tempo, Tick(0), f64::from(SR));
    // Inside the ramp, and after it in the other meter.
    for (start, end) in [(3 * Q + 1_237, 6 * Q), (9 * Q + 11, 13 * Q)] {
        let part = x
            .bounce(BounceRequestRow {
                range: BounceRangeRow::Ticks { start, end },
                ..x.mix()
            })
            .remove(0);
        let from = table.tick_to_frame(Tick(start)) as usize;
        let to = table.tick_to_frame(Tick(end)) as usize;
        let what = format!("{start} to {end}");
        assert!(loudest(&part[FADE..to - from]) > 0.1, "{what}: no loop");
        same(&part[FADE..to - from], &live[from + FADE..to], &what);
    }
    x.s.close().unwrap();
}

/// A range that starts later has at every place what Play from the start has
/// there, but for a fade at its start.
#[test]
fn a_range_has_what_play_from_the_start_has_there() {
    let _g = serial();
    // The tempo changes before the range, so that the loops, which keep
    // their speed, are no longer on its bars; it begins inside a frame.
    let mut a = Song::with(0, |b, seq| {
        b.tempo(seq, &[(0, 120, false), (5 * Q, 97, false)])
            .unwrap();
    });
    let slot = a.looper(a.strip);
    a.plain(slot, 0, Made::beats(3, 1.0));
    a.plain(slot, 1, Made::free(17_771.0, 0.377));
    // One that has not begun its first round there.
    let late = a.looper(a.master());
    a.plain(late, 0, Made::beats(2, 14.0));
    let x = a.open();
    let whole = x.mix_down();
    for (start, end) in [(8 * Q, 12 * Q), (4 * Q + 1_237, 9 * Q + 11), (Q, 3 * Q)] {
        let part = x
            .bounce(BounceRequestRow {
                range: BounceRangeRow::Ticks { start, end },
                ..x.mix()
            })
            .remove(0);
        let tempo = &x.doc.sequence(x.seq).unwrap().tempo;
        let table = core_engine::schedule::TempoTable::build(tempo, Tick(0), f64::from(SR));
        let from = table.tick_to_frame(Tick(start)) as usize;
        let to = table.tick_to_frame(Tick(end)) as usize;
        // The track's own file has a fade of 1.5 ms at an edge too.
        let what = format!("{start} to {end}");
        assert!(loudest(&part[FADE..to - from]) > 0.1, "{what}: no loop");
        same(&part[FADE..to - from], &whole[from + FADE..to], &what);
    }
    x.s.close().unwrap();
}

#[test]
fn stems_carry_the_loop_on_its_strip() {
    let _g = serial();
    let mut a = Song::new();
    let bus = a.b.bus("Drums").unwrap();
    let (on_bus, on_strip) = (a.looper(bus), a.looper(a.strip));
    a.plain(on_bus, 0, Made::beats(3, 0.0));
    a.plain(on_strip, 0, Made::beats(2, 0.0));
    let strip = a.strip;
    let x = a.open();
    let mut stems = x.bounce(x.stems(&[strip, bus]));
    let (bus, keys) = (stems.remove(1), stems.remove(0));
    assert!(loudest(&bus[SONG - BEAT..]) > 0.05, "the bus has its own");
    assert!(loudest(&keys[SONG - BEAT..]) > 0.05, "the track too");
    // Both go to the main output as they are, and nothing else does.
    let mix = x.mix_down();
    for (i, m) in mix.iter().enumerate().take(SONG) {
        let sum = keys[i][0] + bus[i][0];
        assert!((m[0] - sum).abs() < 1e-6, "{i}: {} and not {sum}", m[0]);
    }
    x.s.close().unwrap();
}

/// A track "Voice" with a looper that has both loops, and a bus "Echo" that
/// Loop 1 goes to. Both strips go to Master.
fn voice() -> (Song, PluginInstanceId, StripId) {
    let mut a = Song::new();
    let strip = a.strip;
    let name = "Voice".to_string();
    a.b.mixer(MixerCmd::RenameStrip { strip, name }).unwrap();
    let echo = a.b.bus("Echo").unwrap();
    let slot = a.looper(strip);
    a.plain(slot, 0, Made::beats(2, 0.0));
    a.plain(slot, 1, Made::beats(3, 0.0));
    a.change(slot, 0, LoopChange::Output(Some(Output::Bus(echo))));
    (a, slot, echo)
}

/// The same with one of the loops cleared.
fn voice_without(loop_: usize) -> (Song, StripId) {
    let (mut a, slot, echo) = voice();
    let mut loops = [false; 2];
    loops[loop_] = true;
    a.edit(LooperCmd::Clear { slot, loops });
    (a, echo)
}

#[test]
fn a_routed_loop_is_in_the_stem_of_its_bus() {
    let _g = serial();
    let both = |a: Song, echo: StripId| {
        let voice = a.strip;
        let x = a.open();
        let mut stems = x.bounce(x.stems(&[voice, echo]));
        let mix = x.mix_down();
        x.s.close().unwrap();
        (stems.remove(0), stems.remove(0), mix)
    };
    let (a, _, echo) = voice();
    let (on_voice, on_echo, mix) = both(a, echo);
    let (a, echo) = voice_without(0);
    let (only_two, nothing, _) = both(a, echo);
    let (a, echo) = voice_without(1);
    let (no_loop, only_one, _) = both(a, echo);
    same(&on_echo[..SONG], &only_one[..SONG], "Echo");
    same(&on_voice[..SONG], &only_two[..SONG], "Voice");
    assert_eq!(loudest(&nothing), 0.0);
    assert!(loudest(&only_one[SONG - BEAT..]) > 0.05);
    assert!(loudest(&only_two[SONG - BEAT..]) > 2.0 * loudest(&no_loop));
    for (i, m) in mix.iter().enumerate().take(SONG) {
        let sum = on_voice[i][0] + on_echo[i][0];
        assert!((m[0] - sum).abs() < 1e-6, "{i}: {} and not {sum}", m[0]);
    }
}

const VOICE_OUT: &str = "Looper on Voice was left out. Use To Track first.";
const ONE_OUT: &str = "Looper on Voice: Loop 1 was left out. Use To Track first.";
const TWO_OUT: &str = "Looper on Voice: Loop 2 was left out. Use To Track first.";
const ONE_NOT_CHOSEN: &str =
    "Looper on Voice: Loop 1 was left out. Choose its bus too, or use To Track first.";

impl Open {
    /// What a bounce of these stems says, before and after.
    #[track_caller]
    fn stems_say(&self, strips: &[StripId]) -> Vec<String> {
        let (_, said) = self.bounce_says(self.stems(strips));
        let warning = self.warning(self.stems(strips));
        assert_eq!(warning.unwrap_or_default(), said.join(" "));
        said
    }

    /// What an export of them for another program says.
    #[track_caller]
    fn for_daw_says(&self, strips: &[StripId]) -> Vec<String> {
        let ids = strips.iter().map(|s| s.0).collect();
        self.export_for_daw(Some(ids)).1
    }
}

#[test]
fn a_loop_in_a_stem_is_not_named() {
    let _g = serial();
    let (a, _, echo) = voice();
    let (voice_, master) = (a.strip, a.master());
    let x = a.open();
    for (strips, want) in [
        (vec![echo], vec![TWO_OUT]),
        (vec![voice_], vec![ONE_NOT_CHOSEN]),
        (vec![voice_, echo], vec![]),
    ] {
        assert_eq!(x.stems_say(&strips), want, "{strips:?}");
        assert_eq!(x.for_daw_says(&strips), want, "{strips:?}");
    }
    assert_eq!(x.stems_say(&[master]), Vec::<String>::new());
    assert_eq!(x.warning(x.mix()), None);
    x.s.close().unwrap();
    // Both out for the same reason: one line.
    let (mut a, slot, echo) = voice();
    let other = a.b.bus("Other").unwrap();
    let x = a.open();
    assert_eq!(x.stems_say(&[other]), Vec::<String>::new());
    assert_eq!(x.for_daw_says(&[other]), [VOICE_OUT]);
    x.s.close().unwrap();
    let (mut a, slot_, _) = voice();
    assert_eq!(slot, slot_);
    a.options(slot, false, false);
    let voice_ = a.strip;
    let x = a.open();
    let off = "Looper on Voice was left out: With Song is off.";
    for strips in [vec![voice_], vec![echo], vec![voice_, echo]] {
        assert_eq!(x.stems_say(&strips), [off], "{strips:?}");
        assert_eq!(x.for_daw_says(&strips), [off], "{strips:?}");
    }
    x.s.close().unwrap();
}

/// Both loops out, and one bus would have both.
#[test]
fn a_bus_that_was_not_chosen_is_offered() {
    let _g = serial();
    let (mut a, slot, echo) = voice();
    a.change(slot, 1, LoopChange::Output(Some(Output::Bus(echo))));
    let voice_ = a.strip;
    let x = a.open();
    let both = "Looper on Voice was left out. Choose its bus too, or use To Track first.";
    assert_eq!(x.stems_say(&[voice_]), [both]);
    assert_eq!(x.for_daw_says(&[voice_]), [both]);
    x.s.close().unwrap();
    // Two buses are not one.
    let (mut a, slot, _) = voice();
    let other = a.b.bus("Other").unwrap();
    a.change(slot, 1, LoopChange::Output(Some(Output::Bus(other))));
    let voice_ = a.strip;
    let x = a.open();
    assert_eq!(x.stems_say(&[voice_]), [VOICE_OUT]);
    assert_eq!(x.for_daw_says(&[voice_]), [VOICE_OUT]);
    x.s.close().unwrap();
}

/// With Take Turns Play starts Loop 1 alone.
#[test]
fn a_loop_whose_turn_it_is_not_is_not_named() {
    let _g = serial();
    let (mut a, slot, echo) = voice();
    a.options(slot, true, true);
    a.change(slot, 1, LoopChange::Output(Some(Output::Master)));
    let voice_ = a.strip;
    let x = a.open();
    let none = Vec::<String>::new();
    assert_eq!(x.stems_say(&[voice_, echo]), none);
    assert_eq!(x.for_daw_says(&[voice_, echo]), none);
    assert_eq!(x.stems_say(&[voice_]), [ONE_NOT_CHOSEN]);
    x.s.close().unwrap();
}

/// No channel is chosen: a bus that only a loop goes to is a stem too.
#[test]
fn a_bus_that_a_loop_goes_to_is_in_the_default_stems() {
    let _g = serial();
    let all = |a: &Song| core_io::for_daw::default_strips(a.b.doc(), a.seq).unwrap();
    let (mut a, slot, echo) = voice();
    let voice_ = a.strip;
    assert_eq!(all(&a), [voice_, echo]);
    // Loops the song does not play bring no stem.
    a.options(slot, false, false);
    assert_eq!(all(&a), [voice_]);
    a.options(slot, false, true);
    a.b.mixer(MixerCmd::SetBypass { slot, bypass: true })
        .unwrap();
    assert_eq!(all(&a), [voice_]);
    a.b.mixer(MixerCmd::SetBypass {
        slot,
        bypass: false,
    })
    .unwrap();
    let x = a.open();
    assert_eq!(x.export_for_daw(None).1, Vec::<String>::new());
    x.s.close().unwrap();
}

#[test]
fn a_loop_on_master_is_in_no_channels_stem() {
    let _g = serial();
    let (mut a, slot, echo) = voice();
    a.change(slot, 0, LoopChange::Output(Some(Output::Master)));
    let (voice_, master) = (a.strip, a.master());
    let x = a.open();
    let stems = x.bounce_says(x.stems(&[voice_, echo])).0;
    assert_eq!(loudest(&stems[1]), 0.0);
    let (a, _) = voice_without(0);
    let without = a.open();
    let want = without.bounce(without.stems(&[voice_])).remove(0);
    same(&stems[0][..SONG], &want[..SONG], "Voice");
    without.s.close().unwrap();
    assert_eq!(x.stems_say(&[voice_, echo]), [ONE_OUT]);
    assert_eq!(x.for_daw_says(&[voice_, echo]), [ONE_OUT]);
    // No choice of channels has it.
    assert_eq!(x.stems_say(&[echo]), [ONE_OUT]);
    assert_eq!(x.stems_say(&[master]), Vec::<String>::new());
    assert_eq!(x.warning(x.mix()), None);
    x.s.close().unwrap();
    let (mut a, slot, echo) = voice();
    for loop_ in [0, 1] {
        a.change(slot, loop_, LoopChange::Output(Some(Output::Master)));
    }
    let voice_ = a.strip;
    let x = a.open();
    assert_eq!(x.stems_say(&[voice_, echo]), [VOICE_OUT]);
    assert_eq!(x.for_daw_says(&[voice_, echo]), [VOICE_OUT]);
    x.s.close().unwrap();
}

/// Puts `strip` under a VCA that is muted.
fn muted_vca(b: &mut Builder, strip: StripId) {
    let made = b
        .run(Command::Groups(GroupCmd::NewVca {
            name: "V".into(),
            colour: Swatch::Purple,
            members: vec![strip],
        }))
        .unwrap();
    let vca = made.created.iter().find_map(|i| match i {
        AnyId::Vca(v) => Some(*v),
        _ => None,
    });
    let (vca, mute) = (vca.unwrap(), true);
    b.run(Command::Groups(GroupCmd::SetVcaMute { vca, mute }))
        .unwrap();
}

/// A stem is taken before its own mute, so Voice's has Loop 2. The song is
/// silent, and a bounce says nothing of that.
#[test]
fn a_muted_channel_silences_its_routed_loop_in_stems_too() {
    let _g = serial();
    for how in ["mute", "VCA", "solo"] {
        let (mut a, _, echo) = voice();
        let strip = a.strip;
        match how {
            "mute" => {
                let mute = true;
                a.b.mixer(MixerCmd::SetMute { strip, mute }).unwrap();
            }
            "VCA" => muted_vca(&mut a.b, strip),
            _ => {
                let strip = a.b.bus("Other").unwrap();
                let solo = true;
                a.b.mixer(MixerCmd::SetSolo { strip, solo }).unwrap();
            }
        }
        let x = a.open();
        let (stems, said) = x.bounce_says(x.stems(&[strip, echo]));
        assert!(loudest(&stems[0][SONG - BEAT..]) > 0.05, "{how}");
        assert_eq!(loudest(&stems[1]), 0.0, "{how}");
        assert_eq!(said, Vec::<String>::new(), "{how}");
        assert_eq!(x.for_daw_says(&[strip, echo]), [ONE_OUT], "{how}");
        x.s.close().unwrap();
    }
}

/// Everything a bounce must leave as it is.
fn state_of(x: &Open, slot: PluginInstanceId) -> impl PartialEq + std::fmt::Debug + use<> {
    let snap = x.s.snapshot().unwrap();
    let mut files = Vec::new();
    for folder in ["Media", "Media/Loops"] {
        for e in std::fs::read_dir(x.pkg.join(folder)).unwrap() {
            let p = e.unwrap().path();
            if p.is_file() {
                files.push((p.clone(), std::fs::read(&p).unwrap().len()));
            }
        }
    }
    files.sort();
    let now = x.s.looper_now(slot.0).unwrap();
    let live = now.view.loops.map(|l| (l.state, l.on, l.layers, l.shown));
    let labels = (snap.undo_label, snap.redo_label);
    let media = x.s.media().unwrap().len();
    (labels, now.set, live, media, files)
}

#[test]
fn it_never_records() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, 0, Made::beats(2, 0.0));
    // A looper that nothing was recorded with stays as it is, too.
    let empty = a.looper(a.master());
    let x = a.open();
    x.s.idle().unwrap();
    let before = (state_of(&x, slot), state_of(&x, empty));
    x.mix_down();
    x.s.idle().unwrap();
    assert_eq!((state_of(&x, slot), state_of(&x, empty)), before);
    x.s.close().unwrap();
}

/// Undo and Redo of something else leave the loops as they stand, on or off,
/// and a bounce has them so.
#[test]
fn a_bounce_after_undo_and_redo_has_the_loops_that_are_on() {
    let _g = serial();
    set_fake_input(Some(FakeInput::Signals));
    let mut a = Song::new();
    a.listen();
    let slot = a.looper(a.master());
    a.plain(slot, 0, Made::beats(3, 0.0));
    let x = a.open();
    let seq = x.seq.0;
    let lane = x.s.lanes(seq).unwrap()[0].id;
    let now = || x.s.looper_now(slot.0).unwrap();
    let wait = |what: &str, ok: &dyn Fn() -> bool| {
        let until = Instant::now() + common::wait_limit();
        while !ok() {
            x.s.idle().unwrap();
            assert!(Instant::now() < until, "{what}: {:?}", now());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let press = |press| x.press(slot, press);
    wait("the loop to load", &|| {
        now().view.loading == [false; 2] && now().view.loops[0].layers == 1
    });
    press(Press::Loop(LoopId::One));
    wait("it to play", &|| {
        now().view.loops[0].state == LoopState::Playing
    });
    let mut said = Vec::new();
    for on in [false, true] {
        let name = format!("Now {on}");
        let edit = LaneEdit::Rename { seq, lane, name };
        x.s.edit(EditCommand::Lane { edit }, None).unwrap();
        press(if on {
            Press::Loop(LoopId::One)
        } else {
            Press::Stop
        });
        wait("the song to hear", &|| now().set.loops[0].on == on);
        let want = x.mix_down();
        x.s.undo().unwrap();
        same(&x.mix_down(), &want, &format!("{on}: undo"));
        x.s.redo().unwrap();
        same(&x.mix_down(), &want, &format!("{on}: redo"));
        said.push(want);
    }
    assert!(said[0] != said[1], "the loop is heard");
    x.s.close().unwrap();
    set_fake_input(None);
}

/// The live looper goes on as it was, whatever a bounce does meanwhile, and
/// a loop that records is neither ended by one nor in it.
#[test]
fn a_bounce_while_a_loop_records_has_the_loops_of_the_song() {
    let _g = serial();
    set_fake_input(Some(FakeInput::Signals));
    let mut a = Song::new();
    a.listen();
    let slot = a.looper(a.master());
    a.plain(slot, 0, Made::beats(2, 0.0));
    a.change(
        slot,
        1,
        LoopChange::Length {
            unit: LoopUnit::Free,
            count: 0,
        },
    );
    let x = a.open();
    let state = |i: usize| x.s.looper_now(slot.0).unwrap().view.loops[i].state;
    let wait = |what: &str, ok: &dyn Fn() -> bool| {
        let until = Instant::now() + common::wait_limit();
        while !ok() {
            x.s.idle().unwrap();
            assert!(Instant::now() < until, "{what}: {:?}", (state(0), state(1)));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let press = |id| x.press(slot, Press::Loop(id));
    press(LoopId::Two);
    wait("recording", &|| state(1) == LoopState::Recording);
    let got = x.mix_down();
    assert_eq!(state(1), LoopState::Recording, "it goes on");
    same(&got, &x.play(480, got.len()), "the loops of the song");
    // Ended a moment before: that take is in the bounce.
    press(LoopId::Two);
    wait("the end", &|| state(1) != LoopState::Recording);
    let more = x.mix_down();
    let set = x.s.looper_now(slot.0).unwrap().set;
    assert_eq!(set.loops[1].layers.len(), 1, "it is in the song first");
    assert!(more.len() >= SONG);
    // A layer that cannot be written yet refuses it, and nothing starts.
    x.s.debug_hold_loop_files(true);
    press(LoopId::Two);
    wait("an overdub", &|| state(1) == LoopState::Overdubbing);
    std::thread::sleep(Duration::from_millis(100));
    press(LoopId::Two);
    wait("its end", &|| state(1) == LoopState::Playing);
    let saving = VizError::Busy {
        message: "The loop is still being saved.".into(),
    };
    assert_eq!(x.s.bounce(x.mix()).unwrap_err(), saving);
    assert_eq!(x.s.export_for_daw(x.for_daw(None)).unwrap_err(), saving);
    x.s.debug_hold_loop_files(false);
    x.mix_down();
    x.s.close().unwrap();
    set_fake_input(None);
}

#[test]
fn a_layer_without_its_file_is_named_and_the_rest_plays() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    let one = Made::beats(2, 0.0);
    a.plain(slot, 0, one);
    a.plain(slot, 0, one);
    // Undone: nobody misses it.
    a.plain(slot, 0, one);
    a.edit(LooperCmd::ShowLayers {
        slot,
        loop_: 0,
        shown: 2,
    });
    let files = a.files.clone();
    let x = a.open();
    std::fs::remove_file(x.pkg.join(&files[2])).unwrap();
    std::fs::remove_file(x.pkg.join(&files[3])).unwrap();
    let (mut got, problems) = x.bounce_says(x.mix());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("Loop 1 2: "), "{problems:?}");
    let got = got.remove(0);
    assert!(loudest(&got[SONG - BEAT..]) > 0.05);
    same(&got, &x.play(480, got.len()), "without that layer");
    x.s.close().unwrap();
}

/// A file cut short after the song was opened: what is there plays, as a
/// region's does, and the bounce says so.
#[test]
fn a_loop_file_that_became_shorter_is_named_and_what_is_left_plays() {
    let _g = serial();
    // At the song's rate, and at another.
    for rate in [SR, 44_100] {
        let mut a = Song::new();
        let slot = a.looper(a.master());
        let frames = 2 * rate as usize / 2;
        let made = Made {
            frames: frames as f64,
            rate,
            ..Made::beats(2, 0.0)
        };
        a.plain(slot, 0, made);
        let file = a.files[1].clone();
        let x = a.open();
        // Its last beat.
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(x.pkg.join(file))
            .unwrap();
        let cut = (frames / 2 * 8) as u64;
        let long = file.metadata().unwrap().len();
        file.set_len(long - cut).unwrap();
        drop(file);
        let (mut got, problems) = x.bounce_says(x.mix());
        assert_eq!(
            problems,
            ["Loop 1 1: the loop's file is shorter than it should be"],
            "at {rate}"
        );
        let got = got.remove(0);
        for (i, beat) in got[..SONG].chunks(BEAT).enumerate() {
            let heard = loudest(&beat[1_000..BEAT - 1_000]) > 0.05;
            assert_eq!(heard, i % 2 == 0, "beat {i} at {rate}");
        }
        x.s.close().unwrap();
    }
}

// ---- What is left out, and said ----

#[test]
fn with_song_off_or_another_sequence_is_left_out_and_said() {
    let _g = serial();
    let mut a = Song::new();
    let (other, _) = a.b.sequence("Verse", "Pad", None).unwrap();
    let (strip, master) = (a.strip, a.master());
    let bus = a.b.bus("Drums").unwrap();
    for (strip, name) in [(strip, "Guitar"), (bus, "Drums")] {
        a.b.mixer(MixerCmd::RenameStrip {
            strip,
            name: name.into(),
        })
        .unwrap();
    }
    let off = a.looper(strip);
    a.plain(off, 0, Made::beats(2, 0.0));
    a.options(off, false, false);
    let away = a.looper(bus);
    a.layer_in(other, away, 0, Made::beats(2, 0.0), (1.0, false), noise(5));
    // Nothing is said of a looper without loops, nor of one that is off.
    let empty = a.looper(master);
    a.options(empty, false, false);
    let bypassed = a.looper(master);
    a.plain(bypassed, 0, Made::beats(2, 0.0));
    a.options(bypassed, false, false);
    a.b.mixer(MixerCmd::SetBypass {
        slot: bypassed,
        bypass: true,
    })
    .unwrap();
    let x = a.open();
    let off = "Looper on Guitar was left out: With Song is off.";
    let away = "Looper on Drums was left out: its loops belong to Verse.";
    assert_eq!(x.warning(x.mix()), Some(format!("{off} {away}")));
    let (mut got, problems) = x.bounce_says(x.mix());
    assert_eq!(problems, [off, away]);
    let got = got.remove(0);
    assert!(loudest(&got) < 0.05, "only the track's own file");
    // Of stems, only for what would be in one of them.
    assert_eq!(x.warning(x.stems(&[strip])).as_deref(), Some(off));
    assert_eq!(x.warning(x.stems(&[bus])).as_deref(), Some(away));
    x.s.close().unwrap();
}

/// Two loopers on one strip are one line with a count, as in the file
/// reports.
#[test]
fn a_bounce_says_the_same_of_two_loopers_once() {
    let _g = serial();
    let mut a = Song::new();
    let strip = a.strip;
    a.b.mixer(MixerCmd::RenameStrip {
        strip,
        name: "Guitar".into(),
    })
    .unwrap();
    for _ in 0..2 {
        let slot = a.looper(strip);
        a.plain(slot, 0, Made::beats(2, 0.0));
        a.options(slot, false, false);
    }
    let x = a.open();
    let line = "Looper on Guitar was left out: With Song is off. (2)";
    assert_eq!(x.warning(x.mix()).as_deref(), Some(line));
    assert_eq!(x.warning(x.stems(&[strip])).as_deref(), Some(line));
    assert_eq!(x.bounce_says(x.mix()).1, [line]);
    x.s.close().unwrap();
}

const TO_TRACK: &str = "Looper on Keys was left out. Use To Track first.";

/// The lines a report has about loopers.
fn lines(r: &ReportRow) -> Vec<&str> {
    let about = |i: &&vizdaw_ffi::interchange::ReportItemRow| i.what.starts_with("Looper on ");
    let items = r.items.iter().filter(about);
    items
        .map(|i| {
            assert_eq!(i.kind, ReportKindRow::LeftOut);
            i.what.as_str()
        })
        .collect()
}

/// A song with a looper on the track, bypassed if `bypass`, and an empty one
/// on the main output.
fn one_looper(bypass: bool) -> Open {
    let mut a = Song::new();
    let strip = a.strip;
    a.b.mixer(MixerCmd::RenameStrip {
        strip,
        name: "Keys".into(),
    })
    .unwrap();
    let slot = a.looper(strip);
    a.plain(slot, 0, Made::beats(2, 0.0));
    a.b.mixer(MixerCmd::SetBypass { slot, bypass }).unwrap();
    let empty = a.looper(a.master());
    a.options(empty, false, true);
    a.open()
}

impl Open {
    /// The job's report, once it is done.
    #[track_caller]
    fn report(&self, job: Result<u64, VizError>) -> ReportRow {
        let j = wait_job(&self.s, job.unwrap());
        assert_eq!(j.state, JobStateRow::Done, "{j:?}");
        j.report.unwrap()
    }

    fn for_daw(&self, strips: Option<Vec<u64>>) -> ForDawRequestRow {
        ForDawRequestRow {
            seq: self.seq.0,
            strips,
            container: ContainerRow::Wav,
            depth: BitDepthRow::Float32,
            rate: SR,
            dither: false,
            path: self.out.display().to_string(),
            add_to_project: false,
        }
    }

    /// Exports for another program: its folder, and what check and report
    /// both say of loopers.
    #[track_caller]
    fn export_for_daw(&self, strips: Option<Vec<u64>>) -> (PathBuf, Vec<String>) {
        let req = self.for_daw(strips);
        let check = self.s.export_for_daw_check(req.clone()).unwrap();
        let j = wait_job(&self.s, self.s.export_for_daw(req).unwrap());
        assert_eq!(j.state, JobStateRow::Done, "{j:?}");
        let report = j.report.unwrap();
        assert_eq!(lines(&report), lines(&check.report));
        let warning = check.warning.unwrap_or_default();
        assert!(!warning.contains("Looper"), "said twice: {warning}");
        let folder = PathBuf::from(&j.written[0]);
        let about = std::fs::read_dir(&folder).unwrap().find_map(|e| {
            let p = e.unwrap().path();
            p.extension().is_some_and(|x| x == "txt").then_some(p)
        });
        let about = std::fs::read_to_string(about.unwrap()).unwrap();
        for line in lines(&report) {
            assert_eq!(about.matches(line).count(), 1, "{about}");
        }
        assert_eq!(about.contains("Looper on "), !lines(&report).is_empty());
        (
            folder,
            lines(&report).iter().map(|s| s.to_string()).collect(),
        )
    }
}

#[test]
fn dawproject_and_aaf_say_that_a_looper_is_left_out() {
    let _g = serial();
    // One that is bypassed holds loops that are not in the file either.
    for bypass in [false, true] {
        let x = one_looper(bypass);
        let req = vizdaw_ffi::dawproject::DawprojectExportRequestRow {
            seq: x.seq.0,
            path: x.out.join("a.dawproject").display().to_string(),
            replace: false,
            region_gain: vizdaw_ffi::dawproject::RegionGainRow::LeaveOut,
            blocks: vizdaw_ffi::blocks::BlockRule::SilenceGap { ticks: Q },
        };
        let check = x.s.export_dawproject_check(req.clone()).unwrap();
        assert_eq!(lines(&check), [TO_TRACK]);
        assert_eq!(lines(&x.report(x.s.export_dawproject(req))), [TO_TRACK]);
        let req = AafExportRequestRow {
            seq: x.seq.0,
            path: x.out.display().to_string(),
            embed: false,
            depth: AafDepthRow::Int24,
            stereo: AafStereoRow::MonoPairs,
            hour_start: false,
            fps: AafFpsRow::Fps25,
            clip_gain: true,
            automation: true,
        };
        let check = x.s.export_aaf_check(req.clone()).unwrap();
        assert_eq!(lines(&check), [TO_TRACK]);
        assert_eq!(lines(&x.report(x.s.export_aaf(req))), [TO_TRACK]);
        x.s.close().unwrap();
    }
}

#[test]
fn midi_files_say_that_a_looper_is_left_out() {
    let _g = serial();
    let x = one_looper(false);
    let req = SmfExportRequestRow {
        seq: x.seq.0,
        lanes: Vec::new(),
        path: x.out.join("a.mid").display().to_string(),
        replace: false,
        type0: false,
        ppq: 960,
        mpe: false,
    };
    let check = x.s.export_midi_check(req.clone()).unwrap();
    assert_eq!(lines(&check), [TO_TRACK]);
    assert_eq!(lines(&x.report(x.s.export_midi(req))), [TO_TRACK]);
    let lane = x.doc.sequence(x.seq).unwrap().lanes[0].id;
    let req = ClipExportRequestRow {
        seq: x.seq.0,
        lanes: vec![lane.0],
        path: x.out.join("a.midi2").display().to_string(),
        replace: false,
        start: None,
        end: None,
    };
    let check = x.s.export_midi_clip_check(req.clone()).unwrap();
    assert_eq!(lines(&check), [TO_TRACK]);
    assert_eq!(lines(&x.report(x.s.export_midi_clip(req))), [TO_TRACK]);
    x.s.close().unwrap();
}

/// The stems carry the loops, so only what is in none of them is named.
#[test]
fn for_another_daw_names_the_loopers_that_are_in_no_stem() {
    let _g = serial();
    let mut a = Song::new();
    let (other, _) = a.b.sequence("Verse", "Pad", None).unwrap();
    let (strip, master) = (a.strip, a.master());
    let bus = a.b.bus("Drums").unwrap();
    for (strip, name) in [(strip, "Keys"), (bus, "Drums"), (master, "Main")] {
        a.b.mixer(MixerCmd::RenameStrip {
            strip,
            name: name.into(),
        })
        .unwrap();
    }
    a.b.mixer(MixerCmd::SetOutput {
        strip,
        output: Output::Bus(bus),
    })
    .unwrap();
    let two = Made::beats(2, 0.0);
    for strip in [strip, bus, master] {
        let slot = a.looper(strip);
        a.plain(slot, 0, two);
    }
    let off = a.looper(bus);
    a.plain(off, 0, two);
    a.options(off, false, false);
    let away = a.looper(bus);
    a.layer_in(other, away, 0, two, (1.0, false), noise(5));
    let x = a.open();
    let main = "Looper on Main was left out. Use To Track first.";
    let drums = "Looper on Drums was left out. Use To Track first.";
    let off = "Looper on Drums was left out: With Song is off.";
    let away = "Looper on Drums was left out: its loops belong to Verse.";
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };
    let said = |strips: &[StripId]| {
        let ids = strips.iter().map(|s| s.0).collect();
        sorted(x.export_for_daw(Some(ids)).1)
    };
    let want = |v: &[&str]| sorted(v.iter().map(|s| s.to_string()).collect());
    // Through the bus the track's loops are in its stem.
    assert_eq!(said(&[bus]), want(&[main, off, away]));
    assert_eq!(said(&[strip]), want(&[main, drums, off, away]));
    assert_eq!(said(&[strip, bus]), want(&[main, off, away]));
    // MIDI files alone hold none.
    assert_eq!(said(&[]), want(&[main, TO_TRACK, drums, off, away]));
    x.s.close().unwrap();
}

/// Before bar 1 the loops are silent; from there on a stem is what the bounce
/// of that strip is, sample for sample.
#[test]
fn a_stem_with_a_pickup_equals_the_bounce_from_bar_1() {
    let _g = serial();
    // Bar 1 falls between two frames, and inside a block.
    for (pickup, bpm) in [(2 * Q, 120), (3 * Q + 4_321, 97)] {
        let mut a = Song::with(pickup, |b, seq| {
            b.tempo(seq, &[(0, bpm, false)]).unwrap();
        });
        let slot = a.looper(a.strip);
        a.plain(slot, 0, Made::beats(3, 1.0));
        a.plain(slot, 1, Made::free(17_771.0, 0.377));
        let strip = a.strip;
        let x = a.open();
        let stem = x.bounce(x.stems(&[strip])).remove(0);
        let (folder, said) = x.export_for_daw(Some(vec![strip.0]));
        assert_eq!(said, Vec::<String>::new());
        let audio = std::fs::read_dir(folder.join("Audio")).unwrap();
        let file = audio.map(|e| e.unwrap().path()).next().unwrap();
        let whole = read_wav(&file);
        // The song's end is the same in both, and so is what follows it.
        let bar_1 = whole.len() - stem.len();
        let least = (pickup as f64 / Q as f64) * 60.0 / f64::from(bpm) * f64::from(SR);
        assert!(bar_1 as f64 >= least - 1.0, "{bar_1} before bar 1");
        assert_eq!(loudest(&whole[..bar_1]), 0.0, "the pickup is silent");
        assert!(loudest(&whole[bar_1..bar_1 + FADE * 4]) > 0.05);
        same(&whole[bar_1..], &stem, &format!("at {bpm}"));
        same(&stem, &x.play(480, stem.len()), "as Play from bar 1");
        x.s.close().unwrap();
    }
}
