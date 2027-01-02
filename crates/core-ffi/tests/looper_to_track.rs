//! To Track (looper plan Task 13): a loop on audio tracks of the song.
//!
//! What a track sounds like is compared with the looper itself: both are
//! played by an engine of the test's own, as the app plays the song.
//!
//! One test at a time: the engine host is process-wide.

mod common;

use core_dsp::looper::{LoopId, LoopState, Press, round_start};
use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::Builder;
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::schedule::TempoTable;
use core_engine::transport::PlayState;
use core_host::PluginHost;
use core_host::builtin::looper::{LayerSound, looper_ref};
use core_media::caf::{CafReader, CafWriter, WriteMode};
use core_media::loops::read_layer;
use core_media::stream::{DiskMode, MediaFile};
use core_model::command::looper::{LoopChange, LooperCmd, NewLoop};
use core_model::command::{
    Command, LaneCmd, MixerCmd, NewMedia, RegionCmd, SequenceCmd, SettingsCmd,
};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, Fade, LoopCount};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{LaneId, MediaId, PluginInstanceId, SeqId, StepRowId, StripId};
use core_model::looper::{LoopStopAt, LoopUnit, loop_sets};
use core_model::marks::lane_strip;
use core_model::meter::{Meter, MeterEntry, MeterMap};
use core_model::mixer::{BUILTIN_SYNTH_REF, Output, StripKind};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::sequence::LoopRange;
use core_model::time::{PPQ, Tick};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::looper::ToTrackReport;
use vizdaw_ffi::{JobRow, JobStateRow, Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(None);
    reset_host();
    g
}

const SR: u32 = 48_000;
/// A beat at 120 BPM and [`SR`].
const BEAT: usize = 24_000;
/// 5 ms: the end of a round, where a loop's length is no whole number of
/// frames.
const FADE: usize = 240;
const SLOT_ONE: u8 = 0;

/// Never the same twice, at −14 dB.
fn noise(seed: u64) -> impl Fn(usize) -> f32 {
    move |i| {
        let mut x = (i as u64 ^ (seed << 40)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((x >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * 0.2
    }
}

/// A song being built: one audio track with a quiet file, over 8 bars.
struct Song {
    b: Builder,
    seq: SeqId,
    strip: StripId,
    files: usize,
    /// What the loops are made at.
    rate: u32,
    dir: tempfile::TempDir,
}

fn write(pkg: &Path, path: &str, rate: u32, samples: &[[f32; 2]]) -> String {
    let path = pkg.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mode = WriteMode::Normal;
    let mut w = CafWriter::create(&path, rate, 2, BitDepth::Float32, mode).unwrap();
    w.write(samples.as_flattened()).unwrap();
    w.finish().unwrap().content_hash
}

/// How long a loop is: beats at 120 BPM, or free with so many frames.
#[derive(Clone, Copy)]
enum Long {
    Beats(u32),
    Free(f64),
}

impl Song {
    fn new() -> Song {
        Song::of(BitDepth::Float32, 0)
    }

    fn of(depth: BitDepth, pickup: i64) -> Song {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Builder::new();
        let format = AudioFormat {
            sample_rate: SR,
            depth,
        };
        if b.doc().settings().format != format {
            let swaps = Vec::new();
            b.run(Command::Settings(SettingsCmd::SetFormat { format, swaps }))
                .unwrap();
        }
        let (seq, lane) = b.sequence("Song", "Keys", None).unwrap();
        if pickup > 0 {
            b.run(Command::Sequence(SequenceCmd::SetStartOffset {
                seq,
                offset: Tick(pickup),
            }))
            .unwrap();
        }
        let n = 32 * BEAT;
        let m = b.media("Media/keys.caf", n as u64, 2).unwrap();
        let none = Fade::default();
        b.region(seq, lane, 0, m, 0, n as u64, 0.0, none, none)
            .unwrap();
        let strip = lane_strip(b.doc(), lane).unwrap();
        let sound = noise(99);
        let keys: Vec<_> = (0..n).map(|i| [sound(i) * 0.01; 2]).collect();
        write(&dir.path().join("P.vizdaw"), "Media/keys.caf", SR, &keys);
        b.lane(seq, "Last", None).unwrap();
        Song {
            b,
            seq,
            strip,
            files: 0,
            rate: SR,
            dir,
        }
    }

    fn looper(&mut self, strip: StripId) -> PluginInstanceId {
        let slot = self.b.insert(strip, looper_ref()).unwrap();
        self.edit(LooperCmd::SetOptions {
            slot,
            take_turns: false,
            // The loop is stopped at once all the same.
            stop_at: LoopStopAt::LoopEnd,
            with_song: true,
        });
        slot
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

    /// Track "Last" records the first input.
    fn arm_last(&mut self) {
        use core_model::command::LaneCmd;
        use core_model::lane::{InputChannels, LaneInput};
        let seq = self.seq;
        let lanes = &self.b.doc().sequence(seq).unwrap().lanes;
        let lane = lanes.last().unwrap().id;
        let input = Some(LaneInput::Audio {
            channels: InputChannels::Mono(0),
            return_of: None,
        });
        for cmd in [
            LaneCmd::SetInput { seq, lane, input },
            LaneCmd::SetFlags {
                seq,
                lane,
                mute: None,
                solo: None,
                arm: Some(true),
            },
        ] {
            self.b.run(Command::Lane(cmd)).unwrap();
        }
        // 200 bars: a job on a slow disk ends before the song does.
        self.b
            .run(Command::Sequence(SequenceCmd::SetLength {
                seq,
                length: core_model::sequence::SeqLength::Locked(Tick(800 * Q)),
            }))
            .unwrap();
    }

    fn range(&mut self, start: i64, end: i64) {
        self.b
            .run(Command::Sequence(SequenceCmd::SetLoopRange {
                seq: self.seq,
                range: Some(LoopRange {
                    start: Tick(start),
                    end: Tick(end),
                }),
            }))
            .unwrap();
    }

    /// Puts a layer on a loop.
    fn layer(
        &mut self,
        slot: PluginInstanceId,
        loop_: u8,
        long: Long,
        (speed, reversed): (f32, bool),
        sound: impl Fn(usize) -> f32,
    ) {
        self.files += 1;
        let n = self.files;
        let (unit, beats, exact) = match long {
            Long::Beats(n) => (LoopUnit::Beats, Some(n), f64::from(n * self.rate) / 2.0),
            Long::Free(frames) => (LoopUnit::Free, None, frames),
        };
        let path = format!("Media/Loops/Loop {} {n}.caf", loop_ + 1);
        let frames = (exact * f64::from(speed)).round() as usize;
        let samples: Vec<_> = (0..frames).map(|i| [sound(i), -0.5 * sound(i)]).collect();
        let content_hash = write(
            &self.dir.path().join("P.vizdaw"),
            &path,
            self.rate,
            &samples,
        );
        let seq = self.seq;
        self.edit(LooperCmd::AddLayer {
            slot,
            seq,
            loop_,
            media: NewMedia {
                path,
                sample_rate: self.rate,
                channels: 2,
                length_frames: frames as u64,
                content_hash,
                name: format!("Loop {} {n}", loop_ + 1),
            },
            row: NewLoop {
                unit,
                count: 0,
                beats,
                frames_exact: exact,
                rate: f64::from(self.rate),
                bpm: 120.0,
                beats_per_bar: 4,
                offset_beats: 0.0,
                on: true,
                speed,
                reversed,
            },
        });
    }

    fn plain(&mut self, slot: PluginInstanceId, loop_: u8, long: Long) {
        let seed = self.files as u64 + 1;
        self.layer(slot, loop_, long, (1.0, false), noise(seed));
    }

    fn open(self) -> Open {
        let pkg = self.dir.path().join("P.vizdaw");
        core_model::file::save(&self.b.finish(), &pkg).unwrap();
        let s = Session::open(pkg.display().to_string()).unwrap();
        let trash = self.dir.path().join("Trash").display().to_string();
        s.debug_set_trash_dir(Some(trash));
        Open {
            dir: self.dir,
            pkg,
            s,
            seq: self.seq,
            strip: self.strip,
        }
    }
}

struct Open {
    dir: tempfile::TempDir,
    pkg: PathBuf,
    s: Arc<Session>,
    seq: SeqId,
    strip: StripId,
}

/// A region of a new track.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Copy_ {
    tick: i64,
    media: MediaId,
    offset: u64,
    length: u64,
}

impl Open {
    fn doc(&self) -> Document {
        core_model::file::from_json(&self.s.debug_document_json()).unwrap()
    }

    fn wait(&self, job: u64) -> JobRow {
        let until = Instant::now() + common::wait_limit();
        loop {
            self.s.idle().unwrap();
            let j = self.s.job(job).unwrap();
            if j.state != JobStateRow::Running {
                return j;
            }
            assert!(Instant::now() < until, "job {job} still running");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Puts a loop on tracks, and says what was made.
    #[track_caller]
    fn put(&self, slot: PluginInstanceId, loop_: u8, split: bool) -> ToTrackReport {
        let job = self.s.looper_to_track(slot.0, loop_, split, 0).unwrap();
        let j = self.wait(job);
        assert_eq!(j.state, JobStateRow::Done, "{j:?}");
        self.s.looper_to_track_report(job).unwrap().unwrap()
    }

    #[track_caller]
    fn refused(&self, slot: PluginInstanceId, loop_: u8) -> String {
        match self.s.looper_to_track(slot.0, loop_, false, 0) {
            Err(VizError::Model { message } | VizError::Busy { message }) => message,
            other => panic!("{other:?}"),
        }
    }

    fn copies(&self, lane: LaneId) -> Vec<Copy_> {
        let doc = self.doc();
        let l = doc.lane(self.seq, lane).unwrap();
        let take = l.takes.iter().find(|t| t.id == l.active_take).unwrap();
        let of = |e: &core_model::event::Event| match e.body {
            EventBody::AudioRegion {
                media,
                source_offset,
                length,
                gain_db,
                ..
            } => {
                assert_eq!(gain_db, 0.0);
                Copy_ {
                    tick: e.tick.0,
                    media,
                    offset: source_offset,
                    length,
                }
            }
            _ => panic!("{e:?}"),
        };
        take.events.values().map(of).collect()
    }

    /// The file of a copy.
    fn file(&self, m: MediaId) -> Vec<[f32; 2]> {
        let doc = self.doc();
        let item = &doc.media()[&m];
        let pcm = read_layer(&self.pkg.join(&item.path)).unwrap();
        assert_eq!(pcm.left.len() as u64, item.length_frames);
        pcm.left
            .iter()
            .zip(&pcm.right)
            .map(|(l, r)| [*l, *r])
            .collect()
    }

    fn names(&self) -> Vec<String> {
        let doc = self.doc();
        let lanes = &doc.sequence(self.seq).unwrap().lanes;
        lanes.iter().map(|l| l.name.clone()).collect()
    }

    /// Every file in the song's folder that is no loop's.
    fn on_disk(&self) -> Vec<String> {
        let mut all = Vec::new();
        for dir in ["Media", "Media/.incoming"] {
            let Ok(list) = std::fs::read_dir(self.pkg.join(dir)) else {
                continue;
            };
            let files = list.flatten().filter(|e| e.path().is_file());
            all.extend(files.map(|e| e.file_name().to_string_lossy().into_owned()));
        }
        all.sort();
        all
    }

    /// The song as it is, played from bar 1 by an engine of its own.
    fn play(&self, frames: usize) -> Vec<[f32; 2]> {
        play(&self.doc(), &self.pkg, self.seq, frames)
    }
}

/// The first `frames` that Play from bar 1 gives. The loopers hold the song's
/// loops as its session shows them.
fn play(doc: &Document, pkg: &Path, seq: SeqId, frames: usize) -> Vec<[f32; 2]> {
    let (rate, block) = (f64::from(SR), 480);
    let mut host = PluginHost::new(rate, block).unwrap();
    host.sync(doc);
    host.wait_ready(Duration::from_secs(30));
    let mut cfg = EngineConfig::new(rate);
    cfg.max_frames = block;
    cfg.disk = DiskMode::Manual;
    let sinks = Box::new(OfflineSinks::new(1 << 16));
    let (mut engine, renderer) = Engine::new(cfg, sinks).unwrap();
    engine.set_insert_factory(Box::new(host.factory()));
    let file = |m: &core_model::document::MediaItem| MediaFile {
        id: m.id,
        path: pkg.join(&m.path),
    };
    engine.set_media(doc.media().values().map(file).collect());
    engine.load(doc, seq).unwrap();
    engine.set_loop(false).unwrap();
    engine.locate_tick(Tick(0)).unwrap();
    let mut out = OfflineBackend::new(rate, block);
    out.start(renderer).unwrap();
    let mut stores = Vec::new();
    for (slot, set) in loop_sets(doc) {
        let store = host.looper(slot).unwrap();
        store.show(set, &|m| {
            let path = pkg.join(&doc.media().get(&m)?.path);
            Some(LayerSound::new(&read_layer(&path).ok()?))
        });
        stores.push(store);
    }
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

/// Every frame of `from..to` is the same but for rounding, those within a
/// fade of one of `joins` left out.
#[track_caller]
fn alike(got: &[[f32; 2]], want: &[[f32; 2]], from: usize, joins: &[usize], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    let mut loud = 0.0f32;
    for i in from..got.len() {
        if joins.iter().any(|j| i.abs_diff(*j) <= FADE) {
            continue;
        }
        loud = loud.max(want[i][0].abs());
        for side in 0..2 {
            let (g, w) = (got[i][side], want[i][side]);
            assert!((g - w).abs() < 2e-6, "{what}: {i}: {g}, not {w}");
        }
    }
    assert!(loud > 0.05, "{what}: nothing is heard");
}

const Q: i64 = PPQ;

// ---- Where it goes ----

#[test]
fn one_pass_at_the_nearest_beat_to_the_playhead() {
    let _g = serial();
    let mut a = Song::new();
    let bus = a.b.bus("Drums").unwrap();
    let (strip, output) = (a.strip, Output::Bus(bus));
    a.b.mixer(MixerCmd::SetOutput { strip, output }).unwrap();
    let slot = a.looper(strip);
    a.plain(slot, SLOT_ONE, Long::Beats(3));
    let x = a.open();
    let before = x.names();
    for (at, want) in [
        (0, 0),
        (4 * Q, 4 * Q),
        (4 * Q + 7_679, 4 * Q),
        (4 * Q + 7_681, 5 * Q),
        (7 * Q + 9_000, 8 * Q),
    ] {
        x.s.locate(at).unwrap();
        let made = x.put(slot, SLOT_ONE, false);
        assert_eq!((made.tracks.len(), made.copies), (1, 1));
        let copies = x.copies(made.tracks[0]);
        assert_eq!(copies.len(), 1, "one pass");
        let c = copies[0];
        assert_eq!((c.tick, c.offset), (want, 0), "from {at}");
        assert_eq!(c.length, 3 * BEAT as u64);
        assert_eq!(
            x.s.snapshot().unwrap().undo_label.as_deref(),
            Some("Loop to Track")
        );
        x.s.undo().unwrap();
        assert_eq!(x.names(), before);
    }
    // Below its own track, on a channel of its own that goes where the
    // looper's does; not armed.
    let made = x.put(slot, SLOT_ONE, false);
    assert_eq!(x.names(), ["Keys", "Loop 1", "Last"]);
    let doc = x.doc();
    let lane = doc.lane(x.seq, made.tracks[0]).unwrap();
    assert!(!lane.arm && lane.input.is_none());
    let strip = doc
        .mixer()
        .strip(lane_strip(&doc, lane.id).unwrap())
        .unwrap();
    assert_ne!(strip.id, x.strip);
    assert_eq!((strip.name.as_str(), strip.output), ("Loop 1", output));
    x.s.close().unwrap();
}

/// Another track loops to the song's end, so the song gets no longer and
/// the report says why the region is short. Also on a track that is locked and
/// hidden.
#[test]
fn near_the_songs_end_it_ends_there() {
    use core_model::command::{LaneCmd, RegionCmd};
    use core_model::event::{EventSpec, LoopCount};
    let _g = serial();
    for (followed, flags) in [(true, false), (false, false), (true, true)] {
        let mut a = Song::new();
        let (strip, song) = (a.strip, a.seq);
        let slot = a.looper(strip);
        a.plain(slot, SLOT_ONE, Long::Beats(3));
        if followed {
            let lanes = &a.b.doc().sequence(song).unwrap().lanes;
            let (seq, lane) = (song, lanes.last().unwrap().id);
            let note = EventBody::note(60, 100, Tick(Q));
            let insert = RegionCmd::Insert {
                seq,
                lane,
                tick: Tick(0),
                length: Tick(Q),
                name: None,
                events: vec![EventSpec::new(Tick(0), note)],
            };
            a.b.run(Command::Region(insert)).unwrap();
            let take = a.b.doc().lane(seq, lane).unwrap().active().unwrap();
            let is_region =
                |e: &&core_model::event::Event| matches!(e.body, EventBody::MidiRegion { .. });
            let regions = take.events.values().filter(is_region);
            let fill = RegionCmd::SetLoop {
                regions: regions.map(|e| e.id).collect(),
                loop_count: LoopCount::Fill,
            };
            a.b.run(Command::Region(fill)).unwrap();
        }
        if flags {
            let keys = a.b.doc().sequence(song).unwrap().lanes[0].id;
            let (seq, lanes) = (song, vec![keys]);
            for cmd in [
                LaneCmd::SetHidden {
                    seq,
                    lanes: lanes.clone(),
                    hidden: true,
                },
                LaneCmd::SetLocked {
                    seq,
                    lanes,
                    locked: true,
                },
            ] {
                a.b.run(Command::Lane(cmd)).unwrap();
            }
        }
        let x = a.open();
        // The song is 32 beats long.
        x.s.locate(31 * Q).unwrap();
        let made = x.put(slot, SLOT_ONE, false);
        let copies = x.copies(made.tracks[0]);
        let beats = if followed { 1 } else { 3 };
        assert_eq!((copies.len(), copies[0].tick), (1, 31 * Q));
        assert_eq!(copies[0].length, beats * BEAT as u64, "{followed}");
        let says =
            "Loop 1 ends where the song ended, so that the rest of the song plays as before.";
        let want: &[&str] = if followed { &[says] } else { &[] };
        assert_eq!(made.warnings, want);
        x.s.close().unwrap();
    }
}

/// The beat is the meter's, and a pickup has beats too.
#[test]
fn the_nearest_beat_follows_the_meter_and_never_comes_before_the_song() {
    let _g = serial();
    let mut a = Song::of(BitDepth::Float32, Q + Q / 4);
    let entries = vec![
        MeterEntry {
            tick: Tick(0),
            meter: Meter { num: 3, den: 4 },
            ..a.b.doc().sequence(a.seq).unwrap().meter.entry_at(Tick(0))
        },
        MeterEntry {
            tick: Tick(3 * Q),
            meter: Meter { num: 6, den: 8 },
            ..a.b.doc().sequence(a.seq).unwrap().meter.entry_at(Tick(0))
        },
    ];
    a.b.run(Command::Sequence(SequenceCmd::SetMeter {
        seq: a.seq,
        meter: MeterMap::new(entries).unwrap(),
    }))
    .unwrap();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(2));
    a.plain(slot, 1, Long::Free(31_234.0));
    let x = a.open();
    let start = -(Q + Q / 4);
    for (at, want) in [
        // An eighth is the beat there.
        (3 * Q + 5_000, 3 * Q + Q / 2),
        (-Q + 100, -Q),
        // The nearest one would be before the song begins.
        (start, -Q),
        (start - 5 * Q, -Q),
    ] {
        x.s.locate(at).unwrap();
        let made = x.put(slot, SLOT_ONE, false);
        assert_eq!(x.copies(made.tracks[0])[0].tick, want, "from {at}");
        x.s.undo().unwrap();
    }
    x.s.locate(start).unwrap();
    let made = x.put(slot, 1, false);
    assert_eq!(x.copies(made.tracks[0])[0].tick, start);
    x.s.close().unwrap();
}

#[test]
fn free_goes_exactly_to_the_playhead() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, 1, Long::Free(31_234.4));
    let x = a.open();
    x.s.locate(4 * Q + 1_237).unwrap();
    let made = x.put(slot, 1, false);
    assert_eq!(x.names(), ["Keys", "Loop 2", "Last"]);
    let c = x.copies(made.tracks[0])[0];
    assert_eq!((c.tick, c.offset, c.length), (4 * Q + 1_237, 0, 31_234));
    x.s.close().unwrap();
}

/// A pedal's press counts from when it was made.
#[test]
fn a_press_while_the_song_plays_counts_from_its_own_time() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Free(12_000.0));
    let x = a.open();
    x.s.play_from(x.seq.0, 0, None).unwrap();
    let until = Instant::now() + common::wait_limit();
    while x.s.transport().unwrap().tick < 3 * Q {
        assert!(Instant::now() < until, "it does not play");
        x.s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    let now = x.s.transport().unwrap().tick;
    // One second ago is two beats back.
    let ago = vizdaw_ffi::clock::now_ns() - 1_000_000_000;
    let job = x.s.looper_to_track(slot.0, SLOT_ONE, false, ago).unwrap();
    assert_eq!(x.wait(job).state, JobStateRow::Done);
    let made = x.s.looper_to_track_report(job).unwrap().unwrap();
    let tick = x.copies(made.tracks[0])[0].tick;
    // The engine moves on while this asks.
    assert!((tick - (now - 2 * Q)).abs() < Q / 2, "{tick}, from {now}");
    x.s.close().unwrap();
}

// ---- The song's loop range ----

/// Each copy's first frame is where the looper's round begins.
#[track_caller]
fn on_the_rounds(x: &Open, copies: &[Copy_], start: i64, exact: f64) {
    let doc = x.doc();
    let s = doc.sequence(x.seq).unwrap();
    let table = TempoTable::build(&s.tempo, -s.start_offset, f64::from(SR));
    let first = table.tick_to_frame(Tick(start));
    let mut end = first;
    for (k, c) in copies.iter().enumerate() {
        let at = table.tick_to_frame(Tick(c.tick));
        assert_eq!(at, end, "copy {k} joins the one before");
        assert_eq!(at - c.offset, first + round_start(k as u64, exact), "{k}");
        end = at + c.length;
    }
}

#[test]
fn a_loop_range_is_filled_and_the_last_copy_cut() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(5));
    a.range(4 * Q, 20 * Q);
    let x = a.open();
    x.s.locate(9 * Q).unwrap();
    // Off: one pass.
    let made = x.put(slot, SLOT_ONE, false);
    assert_eq!(x.copies(made.tracks[0])[0].tick, 9 * Q);
    assert_eq!(made.copies, 1);
    x.s.undo().unwrap();
    x.s.set_loop(true).unwrap();
    let made = x.put(slot, SLOT_ONE, false);
    let copies = x.copies(made.tracks[0]);
    assert_eq!(made.copies, 4);
    let at: Vec<_> = copies.iter().map(|c| (c.tick, c.length)).collect();
    let (five, one) = (5 * BEAT as u64, BEAT as u64);
    assert_eq!(
        at,
        [(4 * Q, five), (9 * Q, five), (14 * Q, five), (19 * Q, one)]
    );
    assert!(copies.iter().all(|c| c.media == copies[0].media));
    x.s.close().unwrap();

    // Bar 100 of a loop whose length is not whole, at a tempo it was not
    // made at.
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    let exact = 31_234.37;
    a.plain(slot, SLOT_ONE, Long::Free(exact));
    let tempo = core_model::tempo::TempoMap::constant(core_model::tempo::Bpm(47_300)).unwrap();
    a.b.run(Command::Sequence(SequenceCmd::SetTempo {
        seq: a.seq,
        tempo,
    }))
    .unwrap();
    a.range(1_111, 400 * Q);
    let x = a.open();
    x.s.set_loop(true).unwrap();
    let made = x.put(slot, SLOT_ONE, false);
    let copies = x.copies(made.tracks[0]);
    assert!(copies.len() > 700, "{}", copies.len());
    assert!(copies.iter().all(|c| c.media == copies[0].media));
    on_the_rounds(&x, &copies, 1_111, exact);
    let length = x.doc().media()[&copies[0].media].length_frames;
    assert!(copies.iter().all(|c| c.offset + c.length <= length));
    x.s.close().unwrap();
}

/// A range that is shorter than the loop has the start of it, and the file
/// all of it.
#[test]
fn a_range_shorter_than_the_loop_cuts_its_only_copy() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(8));
    a.range(0, 3 * Q);
    let x = a.open();
    x.s.set_loop(true).unwrap();
    let made = x.put(slot, SLOT_ONE, false);
    let copies = x.copies(made.tracks[0]);
    assert_eq!((copies.len(), copies[0].length), (1, 3 * BEAT as u64));
    assert_eq!(x.file(copies[0].media).len(), 8 * BEAT);
    x.s.close().unwrap();
}

#[test]
fn a_range_with_too_many_copies_is_refused() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Free(1_000.0));
    a.range(0, 1_200 * Q);
    let x = a.open();
    x.s.set_loop(true).unwrap();
    let why = x.refused(slot, SLOT_ONE);
    assert!(why.contains("28800 copies"), "{why}");
    x.s.close().unwrap();
}

// ---- What is heard ----

/// The track sounds as the looper did from bar 1 on, over a range of 10
/// beats. The first round is not compared: the looper fades in. Returns the
/// song with the track.
#[track_caller]
fn sounds_as_the_looper(
    a: Song,
    slot: PluginInstanceId,
    round: f64,
    split: bool,
    what: &str,
) -> Document {
    let mut a = a;
    a.range(0, 10 * Q);
    let x = a.open();
    let frames = 10 * BEAT;
    let live = x.play(frames);
    x.s.set_loop(true).unwrap();
    x.put(slot, SLOT_ONE, split);
    let doc = x.doc();
    let set = loop_sets(&doc).find(|(id, _)| *id == slot).unwrap().1;
    assert!(
        !set.loops[0].on && !set.loops[0].layers.is_empty(),
        "{what}"
    );
    let track = x.play(frames);
    // A round's length is not whole: the left-over is in its last 5 ms.
    let whole = round.fract() == 0.0;
    let joins: Vec<usize> = (0..)
        .map(|k| round_start(k, round) as usize)
        .take_while(|at| *at < frames)
        .filter(|_| !whole)
        .chain([frames])
        .collect();
    alike(&track, &live, round as usize, &joins, what);
    x.s.close().unwrap();
    doc
}

#[test]
fn the_track_sounds_as_the_looper_did() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(3));
    a.plain(slot, SLOT_ONE, Long::Beats(3));
    sounds_as_the_looper(a, slot, 3.0 * BEAT as f64, false, "beats");
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Free(31_234.37));
    sounds_as_the_looper(a, slot, 31_234.37, false, "free");
    // Its channel's fader and pan are the new one's too.
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(2));
    let strip = a.strip;
    a.b.mixer(MixerCmd::SetGain {
        strip,
        gain_db: 3.5,
    })
    .unwrap();
    a.b.mixer(MixerCmd::SetPan { strip, pan: -0.4 }).unwrap();
    sounds_as_the_looper(a, slot, 2.0 * BEAT as f64, false, "fader");
}

/// Beside a track that plays a pattern, hidden and locked: it is heard with
/// both, and the job leaves the track as it was.
#[test]
fn a_pattern_plays_on_beside_it() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(3));
    let synth = a.b.dest("Synth", BUILTIN_SYNTH_REF, 0).unwrap();
    let seq = a.seq;
    let beat = a.b.lane(seq, "Beat", Some(synth)).unwrap();
    let row = StepRow {
        id: StepRowId(1),
        name: "Row 1".into(),
        note: 60,
        dest: None,
        mute: false,
        size: StepSize::Eighth,
        hit_len: 60,
        steps: vec![
            Step {
                velocity: 40_000,
                repeats: 1,
            };
            2
        ],
    };
    let body = EventBody::MidiRegion {
        length: Tick(4 * Q),
        name: Some("Beat".into()),
        loop_count: LoopCount::Count(2),
        fill_cap: None,
        pattern: Some(Arc::new(StepPattern {
            phase: Tick(0),
            swing: 50,
            rows: vec![row],
        })),
    };
    a.b.event(seq, beat, 0, body).unwrap();
    let lanes = vec![beat];
    let hide = LaneCmd::SetHidden {
        seq,
        lanes: lanes.clone(),
        hidden: true,
    };
    let lock = LaneCmd::SetLocked {
        seq,
        lanes,
        locked: true,
    };
    for cmd in [hide, lock] {
        a.b.run(Command::Lane(cmd)).unwrap();
    }
    let was = a.b.doc().lane(seq, beat).unwrap().clone();
    let doc = sounds_as_the_looper(a, slot, 3.0 * BEAT as f64, false, "pattern");
    assert_eq!(doc.lane(seq, beat).unwrap(), &was);
}

/// A song whose Loop 1 goes to bus Echo and has an effect that delays after
/// the looper; its channel is at −6 dB, panned left, and goes to Drums.
fn routed() -> (Song, PluginInstanceId, [Output; 2]) {
    let limiter = || core_host::builtin::builtin_ref("limiter").unwrap();
    let mut a = Song::new();
    let strip = a.strip;
    let [drums, echo] = ["Drums", "Echo"].map(|name| Output::Bus(a.b.bus(name).unwrap()));
    for cmd in [
        MixerCmd::SetOutput {
            strip,
            output: drums,
        },
        MixerCmd::SetGain {
            strip,
            gain_db: -6.0,
        },
        MixerCmd::SetPan { strip, pan: -0.5 },
    ] {
        a.b.mixer(cmd).unwrap();
    }
    let slot = a.looper(strip);
    a.b.insert(strip, limiter()).unwrap();
    a.change(slot, SLOT_ONE, LoopChange::Output(Some(echo)));
    (a, slot, [drums, echo])
}

impl Open {
    /// Where a new track's channel goes, its fader and its pan.
    fn channel(&self, lane: LaneId) -> (Output, f64, f64) {
        let doc = self.doc();
        let strip = lane_strip(&doc, lane).unwrap();
        let s = doc.mixer().strip(strip).unwrap();
        (s.output, s.gain_db, s.pan)
    }
}

#[test]
fn a_routed_loops_track_has_its_output() {
    let _g = serial();
    let (mut a, slot, [drums, echo]) = routed();
    a.plain(slot, 0, Long::Beats(2));
    a.plain(slot, 1, Long::Beats(2));
    let x = a.open();
    for split in [false, true] {
        let made = x.put(slot, 0, split);
        assert_eq!(x.channel(made.tracks[0]), (echo, 0.0, 0.0));
        let made = x.put(slot, 1, split);
        assert_eq!(x.channel(made.tracks[0]), (drums, -6.0, -0.5));
    }
    x.s.close().unwrap();
}

#[test]
fn the_track_of_a_routed_loop_sounds_as_it_did() {
    let _g = serial();
    for split in [false, true] {
        let (mut a, slot, [_, echo]) = routed();
        let Output::Bus(echo) = echo else {
            unreachable!()
        };
        // What comes after the loop's own way out.
        a.b.insert(echo, core_host::builtin::builtin_ref("limiter").unwrap())
            .unwrap();
        for cmd in [
            MixerCmd::SetGain {
                strip: echo,
                gain_db: 2.0,
            },
            MixerCmd::SetPan {
                strip: echo,
                pan: 0.3,
            },
        ] {
            a.b.mixer(cmd).unwrap();
        }
        a.plain(slot, SLOT_ONE, Long::Beats(3));
        a.plain(slot, SLOT_ONE, Long::Beats(3));
        sounds_as_the_looper(a, slot, 3.0 * BEAT as f64, split, "routed");
    }
}

/// So does a trimmed region on a locked track, with what its edge cuts and
/// hides.
#[test]
fn a_trimmed_region_plays_on_beside_it() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(3));
    let synth = a.b.dest("Synth", BUILTIN_SYNTH_REF, 0).unwrap();
    let seq = a.seq;
    let keys = a.b.lane(seq, "Cut", Some(synth)).unwrap();
    let note = |tick, length| EventSpec::new(Tick(tick), EventBody::note(60, 40_000, Tick(length)));
    a.b.run(Command::Region(RegionCmd::Insert {
        seq,
        lane: keys,
        tick: Tick(0),
        length: Tick(4 * Q),
        name: None,
        events: vec![note(0, 3 * Q), note(3 * Q, Q)],
    }))
    .unwrap();
    let all = |doc: &Document| {
        let l = doc.lane(seq, keys).unwrap();
        l.active().unwrap().events.clone()
    };
    let is_region = |e: &&core_model::event::Event| matches!(e.body, EventBody::MidiRegion { .. });
    let region = all(a.b.doc()).values().find(is_region).unwrap().id;
    a.b.run(Command::Region(RegionCmd::Trim {
        region,
        start: Tick(0),
        length: Tick(2 * Q),
    }))
    .unwrap();
    a.b.run(Command::Lane(LaneCmd::SetLocked {
        seq,
        lanes: vec![keys],
        locked: true,
    }))
    .unwrap();
    assert_eq!(all(a.b.doc()).len(), 3);
    let was = a.b.doc().lane(seq, keys).unwrap().clone();
    let doc = sounds_as_the_looper(a, slot, 3.0 * BEAT as f64, false, "trimmed");
    assert_eq!(doc.lane(seq, keys).unwrap(), &was);
}

/// A loop keeps its speed at another tempo, where a tick is no whole number of
/// frames, and at another sample rate.
#[test]
fn it_does_so_at_another_tempo_and_rate() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(2));
    let bpm = core_model::tempo::Bpm(97_300);
    let tempo = core_model::tempo::TempoMap::constant(bpm).unwrap();
    let seq = a.seq;
    a.b.run(Command::Sequence(SequenceCmd::SetTempo { seq, tempo }))
        .unwrap();
    sounds_as_the_looper(a, slot, 2.0 * BEAT as f64, false, "tempo");
    // Two beats, made at 44.1 kHz.
    let mut a = Song::new();
    a.rate = 44_100;
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(2));
    sounds_as_the_looper(a, slot, 2.0 * BEAT as f64, true, "rate");
}

/// Plug-ins that delay, before the looper and elsewhere.
#[test]
fn latency_elsewhere_does_not_move_the_track() {
    let _g = serial();
    let limiter = || core_host::builtin::builtin_ref("limiter").unwrap();
    let mut a = Song::new();
    let bus = a.b.bus("Other").unwrap();
    a.b.insert(bus, limiter()).unwrap();
    a.b.insert(a.strip, limiter()).unwrap();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(3));
    sounds_as_the_looper(a, slot, 3.0 * BEAT as f64, false, "limiters");
}

#[test]
fn reverse_half_and_level_are_in_the_file() {
    let _g = serial();
    let build = || {
        let mut a = Song::new();
        let slot = a.looper(a.strip);
        let two = Long::Beats(2);
        a.plain(slot, SLOT_ONE, two);
        a.layer(slot, SLOT_ONE, two, (2.0, false), noise(41));
        a.layer(slot, SLOT_ONE, two, (1.0, true), noise(42));
        // Undone: in none of it.
        a.layer(slot, SLOT_ONE, two, (1.0, false), noise(43));
        a.edit(LooperCmd::ShowLayers {
            slot,
            loop_: SLOT_ONE,
            shown: 3,
        });
        a.change(slot, SLOT_ONE, LoopChange::Level(-3.5));
        (a, slot)
    };
    let two = 2.0 * BEAT as f64;
    let (a, slot) = build();
    sounds_as_the_looper(a, slot, two, false, "level");
    let (mut a, slot) = build();
    a.change(slot, SLOT_ONE, LoopChange::Reverse(true));
    sounds_as_the_looper(a, slot, two, false, "reverse");
    let (mut a, slot) = build();
    a.change(slot, SLOT_ONE, LoopChange::Half(true));
    sounds_as_the_looper(a, slot, 2.0 * two, false, "half");
    let (mut a, slot) = build();
    a.change(slot, SLOT_ONE, LoopChange::Half(true));
    a.change(slot, SLOT_ONE, LoopChange::Reverse(true));
    sounds_as_the_looper(a, slot, 2.0 * two, true, "both, in layers");
}

#[test]
fn split_makes_one_track_per_shown_layer() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    for _ in 0..3 {
        a.plain(slot, SLOT_ONE, Long::Beats(4));
    }
    a.edit(LooperCmd::ShowLayers {
        slot,
        loop_: SLOT_ONE,
        shown: 2,
    });
    a.range(0, 6 * Q);
    let x = a.open();
    x.s.set_loop(true).unwrap();
    let made = x.put(slot, SLOT_ONE, true);
    assert_eq!((made.tracks.len(), made.copies, made.split), (2, 2, true));
    let names = ["Keys", "Loop 1 layer 1", "Loop 1 layer 2", "Last"];
    assert_eq!(x.names(), names);
    let (one, two) = (x.copies(made.tracks[0]), x.copies(made.tracks[1]));
    assert_ne!(one[0].media, two[0].media);
    // Each has its own layer, and only that.
    for (copies, seed) in [(one, 1), (two, 2)] {
        let (file, sound) = (x.file(copies[0].media), noise(seed));
        assert_eq!(file.len(), 4 * BEAT);
        for (i, f) in file.iter().enumerate() {
            assert!((f[0] - sound(i)).abs() < 1e-6, "layer {seed}, {i}");
        }
    }
    x.s.undo().unwrap();
    assert_eq!(x.names(), ["Keys", "Last"], "one step");
    x.s.close().unwrap();
}

/// Loud loops are not clipped, whatever the song's own depth is.
#[test]
fn a_loud_loop_is_not_clipped_in_a_song_with_whole_numbers() {
    let _g = serial();
    let mut a = Song::of(BitDepth::Int24, 0);
    let slot = a.looper(a.strip);
    a.layer(slot, SLOT_ONE, Long::Beats(1), (1.0, false), |i| {
        (i as f32 * 0.05).sin() * 0.9
    });
    a.change(slot, SLOT_ONE, LoopChange::Level(12.0));
    let x = a.open();
    let made = x.put(slot, SLOT_ONE, false);
    let media = x.copies(made.tracks[0])[0].media;
    let most = x.file(media).iter().fold(0.0f32, |m, f| m.max(f[0].abs()));
    assert!(most > 3.5, "{most}");
    let row = x.s.media().unwrap().into_iter().find(|m| m.id == media.0);
    assert_eq!(row.unwrap().offline, None, "the region plays it");
    let info = CafReader::open(&x.pkg.join(&x.doc().media()[&media].path)).unwrap();
    assert_eq!(info.info().depth, BitDepth::Float32);
    x.s.close().unwrap();
}

// ---- The looper, the song's history and its files ----

impl Open {
    fn state(&self, slot: PluginInstanceId, id: LoopId) -> (LoopState, bool) {
        self.s.idle().unwrap();
        let v = self.s.debug_looper_engine(slot.0).unwrap().loops[usize::from(id == LoopId::Two)];
        (v.state, v.on)
    }

    #[track_caller]
    fn until(&self, what: &str, ok: impl Fn() -> bool) {
        let until = Instant::now() + common::wait_limit();
        while !ok() {
            assert!(Instant::now() < until, "{what}");
            self.s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn on(&self, slot: PluginInstanceId) -> [bool; 2] {
        let doc = self.doc();
        let set = loop_sets(&doc).find(|(id, _)| *id == slot).unwrap().1;
        set.loops.each_ref().map(|l| l.on)
    }
}

/// Two loops that play with the song.
fn both_playing() -> (Open, PluginInstanceId) {
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, 0, Long::Beats(2));
    a.plain(slot, 1, Long::Beats(3));
    let x = a.open();
    let both = |x: &Open| [LoopId::One, LoopId::Two].map(|id| x.state(slot, id).0);
    x.s.play_from(x.seq.0, 0, None).unwrap();
    x.until("both play", || both(&x) == [LoopState::Playing; 2]);
    // The engine plays a loop, silent, before its files are read. The panel
    // says Loading until then, and a press is refused.
    x.until("the files", || {
        x.s.looper_now(slot.0).unwrap().view.loading == [false; 2]
    });
    (x, slot)
}

#[test]
fn the_looper_stops_and_keeps_its_loop() {
    let _g = serial();
    let (x, slot) = both_playing();
    let layers = |x: &Open| {
        let doc = x.doc();
        let set = loop_sets(&doc).next().unwrap().1.clone();
        set.loops.map(|l| (l.layers, l.shown))
    };
    let before = layers(&x);
    x.put(slot, SLOT_ONE, false);
    x.until("Loop 1 stops", || {
        x.state(slot, LoopId::One) == (LoopState::Stopped, false)
    });
    assert_eq!(x.state(slot, LoopId::Two), (LoopState::Playing, true));
    x.until("the song says so", || x.on(slot) == [false, true]);
    assert_eq!(layers(&x), before);
    // Its button plays it again.
    x.s.looper_press(slot.0, Press::Loop(LoopId::One), 0)
        .unwrap();
    x.until("it plays again", || {
        x.state(slot, LoopId::One).0 == LoopState::Playing
    });
    x.s.close().unwrap();
}

/// A loop that is on while the song stands still no longer comes in with Play.
#[test]
fn a_loop_that_waits_for_play_stays_silent() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, 0, Long::Beats(2));
    a.plain(slot, 1, Long::Beats(3));
    let x = a.open();
    x.put(slot, SLOT_ONE, false);
    assert_eq!(x.on(slot), [false, true]);
    // The engine first runs now, and has the loops from the song.
    x.s.play_from(x.seq.0, 0, None).unwrap();
    x.until("Loop 2 plays", || {
        x.state(slot, LoopId::Two).0 == LoopState::Playing
    });
    assert_eq!(x.state(slot, LoopId::One), (LoopState::Stopped, false));
    // The same with an engine that had it on.
    x.s.looper_press(slot.0, Press::Loop(LoopId::One), 0)
        .unwrap();
    x.until("it plays", || {
        x.state(slot, LoopId::One) == (LoopState::Playing, true)
    });
    x.s.stop().unwrap();
    x.until("it waits for Play", || {
        x.state(slot, LoopId::One) == (LoopState::Stopped, true)
    });
    x.put(slot, SLOT_ONE, false);
    x.until("it is off", || {
        x.state(slot, LoopId::One) == (LoopState::Stopped, false)
    });
    x.s.play_from(x.seq.0, 0, None).unwrap();
    x.until("Loop 2 plays again", || {
        x.state(slot, LoopId::Two).0 == LoopState::Playing
    });
    assert_eq!(x.state(slot, LoopId::One), (LoopState::Stopped, false));
    x.s.close().unwrap();
}

#[test]
fn undo_takes_back_tracks_media_and_starts_nothing() {
    let _g = serial();
    let (x, slot) = both_playing();
    let before = x.doc();
    let made = x.put(slot, SLOT_ONE, false);
    x.until("Loop 1 stops", || {
        x.state(slot, LoopId::One) == (LoopState::Stopped, false)
    });
    let after = x.doc();
    let media = x.copies(made.tracks[0])[0].media;
    assert!(after.media().contains_key(&media));
    x.s.undo().unwrap();
    let undone = x.doc();
    assert_eq!(undone.media(), before.media());
    assert_eq!(undone.sequences(), before.sequences());
    assert_eq!(undone.outputs(), before.outputs());
    assert_eq!(undone.mixer().strips().len(), before.mixer().strips().len());
    // Neither now nor with the song's next Play.
    x.s.stop().unwrap();
    x.until("the song stops", || {
        x.state(slot, LoopId::Two).0 == LoopState::Stopped
    });
    x.s.play_from(x.seq.0, 0, None).unwrap();
    x.until("Loop 2 plays", || {
        x.state(slot, LoopId::Two).0 == LoopState::Playing
    });
    assert_eq!(x.state(slot, LoopId::One), (LoopState::Stopped, false));
    assert_eq!(x.on(slot), [false, true]);
    // Redo has all of it back, and its file.
    x.s.redo().unwrap();
    assert_eq!(x.names(), ["Keys", "Loop 1", "Last"]);
    assert_eq!(x.file(media).len(), 2 * BEAT);
    assert_eq!(x.state(slot, LoopId::One), (LoopState::Stopped, false));
    x.s.close().unwrap();
}

#[test]
fn effects_after_the_looper_are_told_of() {
    let _g = serial();
    for (before, after, bypass, told) in [
        (false, false, false, false),
        (true, false, false, false),
        (false, true, false, true),
        (false, true, true, false),
    ] {
        let mut a = Song::new();
        let limiter = || core_host::builtin::builtin_ref("limiter").unwrap();
        if before {
            a.b.insert(a.strip, limiter()).unwrap();
        }
        let slot = a.looper(a.strip);
        if after {
            let slot = a.b.insert(a.strip, limiter()).unwrap();
            a.b.mixer(MixerCmd::SetBypass { slot, bypass }).unwrap();
        }
        a.plain(slot, SLOT_ONE, Long::Beats(1));
        let x = a.open();
        let made = x.put(slot, SLOT_ONE, false);
        assert_eq!(made.effects_not_copied, told, "{before} {after} {bypass}");
        x.s.close().unwrap();
    }
}

/// A loop with an output of its own skipped them already.
#[test]
fn effects_after_the_looper_do_not_matter_to_a_routed_loop() {
    let _g = serial();
    let (mut a, slot, _) = routed();
    a.plain(slot, 0, Long::Beats(1));
    a.plain(slot, 1, Long::Beats(1));
    let x = a.open();
    assert!(!x.put(slot, 0, false).effects_not_copied);
    assert!(x.put(slot, 1, false).effects_not_copied, "the other loop");
    x.s.close().unwrap();
}

/// One in the EQ slot comes before every insert.
#[test]
fn an_insert_after_a_looper_in_the_eq_slot_is_told_of() {
    let _g = serial();
    for told in [false, true] {
        let mut a = Song::new();
        let strip = a.strip;
        a.b.mixer(MixerCmd::SetEq {
            strip,
            plugin: Some(looper_ref()),
        })
        .unwrap();
        let eq = a.b.doc().mixer().strip(strip).unwrap().eq.as_ref();
        let slot = eq.unwrap().id;
        if told {
            let limiter = core_host::builtin::builtin_ref("limiter").unwrap();
            a.b.insert(strip, limiter).unwrap();
        }
        a.plain(slot, SLOT_ONE, Long::Beats(1));
        let x = a.open();
        assert_eq!(x.put(slot, SLOT_ONE, false).effects_not_copied, told);
        x.s.close().unwrap();
    }
}

/// A looper on a bus has no track of its own.
#[test]
fn a_bus_loopers_track_goes_to_the_end() {
    let _g = serial();
    let mut a = Song::new();
    let bus = a.b.bus("Drums").unwrap();
    let slot = a.looper(bus);
    a.plain(slot, SLOT_ONE, Long::Beats(1));
    let x = a.open();
    x.put(slot, SLOT_ONE, false);
    assert_eq!(x.names(), ["Keys", "Last", "Loop 1"]);
    x.s.close().unwrap();
}

/// The new track of a looper on the master plays through the master's effects
/// as the loop did.
#[test]
fn the_masters_effects_are_not_missed() {
    let _g = serial();
    let mut a = Song::new();
    let master = a.b.doc().mixer().find_kind(StripKind::Master).unwrap();
    let slot = a.looper(master);
    let limiter = core_host::builtin::builtin_ref("limiter").unwrap();
    a.b.insert(master, limiter).unwrap();
    a.plain(slot, SLOT_ONE, Long::Beats(1));
    let x = a.open();
    assert!(!x.put(slot, SLOT_ONE, false).effects_not_copied);
    x.s.close().unwrap();
}

#[test]
fn what_cannot_be_put_on_a_track_says_why() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(1));
    a.plain(slot, SLOT_ONE, Long::Beats(1));
    let x = a.open();
    let before = (x.s.debug_document_json(), x.on_disk());
    assert_eq!(x.refused(slot, 1), "Loop 2 is empty.");
    assert_eq!(
        x.refused(PluginInstanceId(9_999), 0),
        "that plug-in is not a looper"
    );
    // A layer whose file is gone: no file with a hole in it.
    let gone = x.pkg.join("Media/Loops/Loop 1 2.caf");
    std::fs::rename(&gone, x.dir.path().join("gone.caf")).unwrap();
    x.s.recheck_media().unwrap();
    assert_eq!(x.refused(slot, 0), "Loop 1 2: the loop's file is offline");
    // Shorter than it was, which only reading it shows.
    std::fs::rename(x.dir.path().join("gone.caf"), &gone).unwrap();
    x.s.recheck_media().unwrap();
    x.s.debug_hold_jobs(true).unwrap();
    let job = x.s.looper_to_track(slot.0, 0, true, 0).unwrap();
    std::fs::remove_file(&gone).unwrap();
    write(&x.pkg, "Media/Loops/Loop 1 2.caf", SR, &[[0.1; 2]; 100]);
    x.s.debug_hold_jobs(false).unwrap();
    let j = x.wait(job);
    assert_eq!(j.state, JobStateRow::Failed);
    let why = "Loop 1 2: the loop's file is shorter than it should be";
    assert_eq!(j.message.as_deref(), Some(why));
    assert_eq!(x.s.looper_to_track_report(job).unwrap(), None);
    assert_eq!((x.s.debug_document_json(), x.on_disk()), before);
    x.s.close().unwrap();
}

#[test]
fn a_loop_that_records_is_left_alone() {
    let _g = serial();
    let (x, slot) = both_playing();
    x.s.looper_press(slot.0, Press::Loop(LoopId::One), 0)
        .unwrap();
    x.until("it records", || {
        x.state(slot, LoopId::One).0 == LoopState::Overdubbing
    });
    assert_eq!(x.refused(slot, 0), "Stop recording the loop first.");
    // One that begins to record while its track is made goes on.
    // A press soon after another is a bounce.
    let pause = || std::thread::sleep(Duration::from_millis(100));
    pause();
    let job = {
        x.s.looper_press(slot.0, Press::Loop(LoopId::One), 0)
            .unwrap();
        x.until("it is kept", || {
            x.state(slot, LoopId::One).0 == LoopState::Playing
        });
        x.s.debug_hold_jobs(true).unwrap();
        x.s.looper_to_track(slot.0, 0, false, 0).unwrap()
    };
    pause();
    x.s.looper_press(slot.0, Press::Loop(LoopId::One), 0)
        .unwrap();
    x.until("it records again", || {
        x.state(slot, LoopId::One).0 == LoopState::Overdubbing
    });
    x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(x.wait(job).state, JobStateRow::Done);
    pause();
    assert_eq!(x.state(slot, LoopId::One), (LoopState::Overdubbing, true));
    x.s.close().unwrap();
}

#[test]
fn a_cancelled_one_leaves_nothing_behind() {
    let _g = serial();
    let (x, slot) = both_playing();
    let (song, files) = (x.doc(), x.on_disk());
    x.s.debug_hold_jobs(true).unwrap();
    let job = x.s.looper_to_track(slot.0, 0, false, 0).unwrap();
    x.s.cancel_job(job).unwrap();
    x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(x.wait(job).state, JobStateRow::Cancelled);
    assert_eq!(x.on_disk(), files);
    assert_eq!(x.names(), ["Keys", "Last"]);
    assert_eq!(x.doc().media(), song.media());
    assert_eq!(x.state(slot, LoopId::One), (LoopState::Playing, true));
    x.s.close().unwrap();
}

/// The song has changed when the files are there: they go, and nothing else.
#[test]
fn a_looper_that_is_gone_by_then_leaves_no_files() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(1));
    a.plain(slot, SLOT_ONE, Long::Beats(1));
    let x = a.open();
    let files = x.on_disk();
    let hold = |on| x.s.debug_hold_jobs(on).unwrap();
    hold(true);
    let job = x.s.looper_to_track(slot.0, 0, true, 0).unwrap();
    x.s.remove_insert(slot.0).unwrap();
    hold(false);
    assert_eq!(x.wait(job).state, JobStateRow::Failed);
    assert_eq!(x.on_disk(), files);
    assert_eq!(x.names(), ["Keys", "Last"]);
    // A loop that has another layer by then plays on: that one is on no track.
    x.s.undo().unwrap();
    hold(true);
    let job = x.s.looper_to_track(slot.0, 0, false, 0).unwrap();
    x.s.looper_edit(LooperCmd::ShowLayers {
        slot,
        loop_: 0,
        shown: 1,
    })
    .unwrap();
    hold(false);
    assert_eq!(x.wait(job).state, JobStateRow::Done);
    assert_eq!(x.on(slot), [true, false]);
    x.s.close().unwrap();
}

/// A track that is ready while the song records lands after the take, as a
/// step of its own, and the loop plays until then.
#[test]
fn undoing_a_take_leaves_a_track_that_was_ready_meanwhile() {
    let _g = serial();
    set_fake_input(Some(core_engine::offline::FakeInput::Signals));
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(2));
    a.arm_last();
    let x = a.open();
    let takes = || {
        let doc = x.doc();
        let last = &doc.sequence(x.seq).unwrap().lanes;
        let last = last.iter().find(|l| l.name == "Last").unwrap();
        last.takes.iter().map(|t| t.events.len()).sum::<usize>()
    };
    for at_once in [true, false] {
        x.s.debug_hold_jobs(true).unwrap();
        let job = x.s.looper_to_track(slot.0, 0, false, 0).unwrap();
        let spec = vizdaw_ffi::RecordSpecRow {
            replace: true,
            punch: None,
            looped: false,
            count_in_bars: 0,
            pre_roll_bars: 0,
            passes_as_takes: true,
        };
        x.s.record(x.seq.0, spec).unwrap();
        x.s.debug_hold_jobs(false).unwrap();
        x.until("the file", || x.s.debug_jobs_settled());
        x.until("a take", || x.s.record_state().unwrap().frames > 4_800);
        let then = (x.s.job(job).unwrap().state, x.on(slot)[0]);
        x.s.stop().unwrap();
        let label = || x.s.snapshot().unwrap().undo_label.unwrap();
        assert_eq!((label().as_str(), takes()), ("Record", 1));
        if at_once {
            x.s.undo().unwrap();
            assert_eq!(takes(), 0);
        }
        assert_eq!(x.wait(job).state, JobStateRow::Done);
        // With the take, Last plays through the looper's strip too.
        let names = if at_once {
            ["Keys", "Loop 1", "Last"]
        } else {
            ["Keys", "Last", "Loop 1"]
        };
        assert_eq!(x.names(), names);
        assert_eq!(then, (JobStateRow::Running, true));
        assert_eq!(x.on(slot), [false; 2]);
        assert_eq!(label(), "Loop to Track");
        x.s.undo().unwrap();
        assert_eq!(x.names(), ["Keys", "Last"]);
        assert_eq!(takes(), usize::from(!at_once), "the take stays");
        // For the second time round.
        x.s.looper_press(slot.0, Press::Loop(LoopId::One), 0)
            .unwrap();
        x.until("it plays", || x.on(slot)[0]);
        x.s.stop().unwrap();
    }
    x.s.close().unwrap();
}

/// The track has the loop's level, Half and Reverse as they were: with
/// another by then the loop is not the same any more, and plays on.
#[test]
fn a_loop_that_is_set_otherwise_by_then_plays_on() {
    let _g = serial();
    for change in [
        LoopChange::Level(-9.0),
        LoopChange::Half(true),
        LoopChange::Reverse(true),
    ] {
        let mut a = Song::new();
        let slot = a.looper(a.strip);
        a.plain(slot, SLOT_ONE, Long::Beats(1));
        let x = a.open();
        x.s.debug_hold_jobs(true).unwrap();
        let job = x.s.looper_to_track(slot.0, 0, false, 0).unwrap();
        x.s.looper_edit(LooperCmd::Set {
            slot,
            loop_: 0,
            change,
        })
        .unwrap();
        x.s.debug_hold_jobs(false).unwrap();
        assert_eq!(x.wait(job).state, JobStateRow::Done);
        assert_eq!(x.on(slot), [true, false]);
        x.s.close().unwrap();
    }
}

/// The output is not in the file: the track gets the one that the loop has
/// when it lands, and the loop stops as usual.
#[test]
fn an_output_changed_during_the_job() {
    let _g = serial();
    for (from, to) in [(1, Some(0)), (1, None), (0, Some(1))] {
        let (mut a, slot, ways) = routed();
        a.plain(slot, SLOT_ONE, Long::Beats(1));
        a.change(slot, SLOT_ONE, LoopChange::Output(Some(ways[from])));
        let x = a.open();
        x.s.debug_hold_jobs(true).unwrap();
        let job = x.s.looper_to_track(slot.0, 0, false, 0).unwrap();
        let output = to.map(|i: usize| ways[i]);
        x.s.looper_edit(LooperCmd::Set {
            slot,
            loop_: 0,
            change: LoopChange::Output(output),
        })
        .unwrap();
        x.s.debug_hold_jobs(false).unwrap();
        assert_eq!(x.wait(job).state, JobStateRow::Done);
        let made = x.s.looper_to_track_report(job).unwrap().unwrap();
        let want = match output {
            Some(output) => (output, 0.0, 0.0),
            None => (ways[0], -6.0, -0.5),
        };
        assert_eq!(x.channel(made.tracks[0]), want, "{from} {to:?}");
        assert_eq!(made.effects_not_copied, to.is_none(), "{from} {to:?}");
        assert_eq!(x.on(slot), [false, false], "{from} {to:?}");
        x.s.close().unwrap();
    }
}

/// A looper that takes no press cannot be stopped: the user is told.
#[test]
fn a_stop_that_is_refused_is_told() {
    let _g = serial();
    let (x, slot) = both_playing();
    // In a bypass no block takes the presses, but for the last few.
    x.s.set_bypass(slot.0, true).unwrap();
    x.s.debug_hold_jobs(true).unwrap();
    let job = x.s.looper_to_track(slot.0, 0, false, 0).unwrap();
    let refused = || x.s.looper_press(slot.0, Press::Stop, 0).is_err();
    x.until("presses are refused, and stay so", || {
        while !refused() {}
        std::thread::sleep(Duration::from_millis(100));
        refused()
    });
    x.s.debug_hold_jobs(false).unwrap();
    // No `idle`, which would tell the line.
    let until = Instant::now() + common::wait_limit();
    while x.s.job(job).unwrap().state == JobStateRow::Running {
        assert!(Instant::now() < until, "still running");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(x.s.job(job).unwrap().state, JobStateRow::Done);
    let told = x.s.idle().unwrap().problems;
    let line = "Loop 1 could not be stopped: it may sound beside its new track.";
    assert!(told.iter().any(|p| p == line), "{told:?}");
    x.s.close().unwrap();
}

/// What reads the song's files or moves them waits for the job.
#[test]
fn save_as_and_exports_wait_for_the_job() {
    let _g = serial();
    let mut a = Song::new();
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(1));
    let x = a.open();
    x.s.debug_hold_jobs(true).unwrap();
    let job = x.s.looper_to_track(slot.0, 0, false, 0).unwrap();
    let at = |name: &str| x.dir.path().join(name).display().to_string();
    let export = vizdaw_ffi::dawproject::DawprojectExportRequestRow {
        seq: x.seq.0,
        path: at("Q.dawproject"),
        replace: false,
        region_gain: vizdaw_ffi::dawproject::RegionGainRow::Apply,
        blocks: vizdaw_ffi::blocks::BlockRule::FixedBars { bars: 4 },
    };
    let format = vizdaw_ffi::ProjectFormatRow {
        sample_rate: 44_100,
        depth: vizdaw_ffi::BitDepthRow::Int24,
    };
    let all: [(&str, Result<(), VizError>); 3] = [
        ("save as", x.s.save_as(at("Q.vizdaw"))),
        ("export", x.s.export_dawproject(export).map(|_| ())),
        ("format", x.s.set_project_format(format).map(|_| ())),
    ];
    for (what, r) in all {
        assert!(matches!(r, Err(VizError::Busy { .. })), "{what}: {r:?}");
    }
    assert!(!x.dir.path().join("Q.vizdaw").exists());
    x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(x.wait(job).state, JobStateRow::Done);
    x.s.save_as(at("Q.vizdaw")).unwrap();
    x.s.close().unwrap();
}

/// The new file is the song's: Save As takes it along, and it opens again.
#[test]
fn the_file_goes_with_the_song() {
    let _g = serial();
    let mut a = Song::of(BitDepth::Int24, 0);
    let slot = a.looper(a.strip);
    a.plain(slot, SLOT_ONE, Long::Beats(2));
    let x = a.open();
    let made = x.put(slot, SLOT_ONE, false);
    let media = x.copies(made.tracks[0])[0].media;
    let want = x.file(media);
    // The loop is cleared: its track stays.
    x.s.looper_press(slot.0, Press::Clear(LoopId::One), 0)
        .unwrap();
    let to = x.dir.path().join("Q.vizdaw");
    x.s.save_as(to.display().to_string()).unwrap();
    x.s.close().unwrap();
    std::fs::remove_dir_all(&x.pkg).unwrap();
    let s = Session::open(to.display().to_string()).unwrap();
    let y = Open { s, pkg: to, ..x };
    assert_eq!(y.file(media), want);
    let row = y.s.media().unwrap().into_iter().find(|m| m.id == media.0);
    assert_eq!(row.unwrap().offline, None);
    assert_eq!(y.names(), ["Keys", "Loop 1", "Last"]);
    let doc = y.doc();
    let kind = doc
        .mixer()
        .strip(lane_strip(&doc, made.tracks[0]).unwrap())
        .unwrap()
        .kind;
    assert!(matches!(kind, StripKind::AudioPath(_)));
    y.s.close().unwrap();
}
