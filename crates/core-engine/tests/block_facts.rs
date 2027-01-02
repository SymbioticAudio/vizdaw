//! What the engine tells a plug-in about each block: the running count of
//! device frames, the time it is heard, the meter, and jumps in the song.

use core_engine::backend::{AudioBackend, BlockInfo, StereoBuf};
use core_engine::count_in::CountIn;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::{EffectNode, InsertFactory, ProcessStatus, TestInserts};
use core_engine::input::{InputSpec, MonitorRoute};
use core_engine::offline::{FakeInput, OfflineBackend, OfflineSinks};
use core_engine::transport::PlayEnd;
use core_model::command::{Command, LaneCmd, MixerCmd, RoutingCmd, SequenceCmd};
use core_model::document::Document;
use core_model::ids::{AnyId, SeqId, StripId};
use core_model::lane::MonitorMode;
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::mixer::{GAIN_FLOOR_DB, Output, PluginSlot, StripKind};
use core_model::sequence::SeqLength;
use core_model::time::Tick;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: f64 = 48_000.0;
const BLOCK: u32 = 512;
const BAR: i64 = 4 * Q;
/// No block stalls.
const NEVER: u64 = u64::MAX;

/// Every part a [`Listener`] was given: its frames and facts.
type Seen = Arc<Mutex<Vec<(u32, BlockInfo)>>>;

/// Keeps the facts of every part it renders.
struct Listener {
    seen: Seen,
    exact: bool,
    latency: u32,
    /// The part starting at this run frame waits for `go`.
    stall_at: Arc<AtomicU64>,
    go: Arc<AtomicBool>,
}

impl EffectNode for Listener {
    fn latency(&self) -> u32 {
        self.latency
    }
    fn process(&mut self, _: u32, _: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
    fn needs_exact_wraps(&self) -> bool {
        self.exact
    }
    fn process_block(
        &mut self,
        frames: u32,
        _: &mut StereoBuf,
        _: Option<&StereoBuf>,
        info: &BlockInfo,
    ) -> ProcessStatus {
        if info.run == self.stall_at.load(Ordering::Acquire) {
            let until = Instant::now() + Duration::from_secs(20);
            while !self.go.load(Ordering::Acquire) && Instant::now() < until {
                std::hint::spin_loop();
            }
        }
        self.seen.lock().unwrap().push((frames, *info));
        ProcessStatus::Ok
    }
}

/// Makes [`Listener`]s.
struct Listeners {
    seen: Seen,
    exact: bool,
    latency: u32,
    stall_at: Arc<AtomicU64>,
    go: Arc<AtomicBool>,
}

impl InsertFactory for Listeners {
    fn make(&mut self, _: &PluginSlot, _: f64, _: u32) -> Result<Box<dyn EffectNode>, String> {
        Ok(Box::new(Listener {
            seen: Arc::clone(&self.seen),
            exact: self.exact,
            latency: self.latency,
            stall_at: Arc::clone(&self.stall_at),
            go: Arc::clone(&self.go),
        }))
    }
}

/// An empty song `bars` 4/4 bars long at 120 with a listener on a bus: no
/// audio and no automation.
fn song(bars: i64) -> (Builder, SeqId) {
    let mut b = Builder::new();
    let (seq, _) = b.sequence("Song", "Track", None).unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(bars * BAR)),
    }))
    .unwrap();
    let bus = b.bus("Bus").unwrap();
    b.insert(bus, TestInserts::plugin("listener")).unwrap();
    (b, seq)
}

fn set_meter(b: &mut Builder, seq: SeqId, entries: &[(i64, u8, u8)]) {
    let meter = MeterMap::new(
        entries
            .iter()
            .map(|(t, num, den)| MeterEntry {
                tick: Tick(*t),
                meter: Meter {
                    num: *num,
                    den: *den,
                },
                key: KeySig::default(),
            })
            .collect(),
    )
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetMeter { seq, meter }))
        .unwrap();
}

struct Rig {
    engine: Engine,
    out: OfflineBackend,
    seen: Seen,
    stall_at: Arc<AtomicU64>,
    go: Arc<AtomicBool>,
}

impl Rig {
    fn new(doc: &Document, seq: SeqId, exact: bool) -> Rig {
        let cfg = EngineConfig::new(RATE);
        Rig::with(
            doc,
            seq,
            exact,
            0,
            cfg,
            OfflineBackend::new(RATE, BLOCK),
            NEVER,
        )
    }

    /// A worker renders the graph, with a deadline of about 430 ms; the
    /// part starting at run frame `stall_at` misses it.
    fn stalling(doc: &Document, seq: SeqId, stall_at: u64) -> Rig {
        let mut cfg = EngineConfig::new(RATE);
        cfg.workers = 1;
        cfg.deadline = Some(40.0);
        let out = OfflineBackend::new(RATE, BLOCK);
        let r = Rig::with(doc, seq, true, 0, cfg, out, stall_at);
        r.engine.set_callback_helps(false);
        r
    }

    fn with(
        doc: &Document,
        seq: SeqId,
        exact: bool,
        latency: u32,
        cfg: EngineConfig,
        mut out: OfflineBackend,
        stall_at: u64,
    ) -> Rig {
        let seen = Seen::default();
        let stall_at = Arc::new(AtomicU64::new(stall_at));
        let go = Arc::new(AtomicBool::new(false));
        let (mut engine, renderer) = Engine::new(cfg, Box::new(OfflineSinks::new(64))).unwrap();
        engine.set_insert_factory(Box::new(Listeners {
            seen: Arc::clone(&seen),
            exact,
            latency,
            stall_at: Arc::clone(&stall_at),
            go: Arc::clone(&go),
        }));
        engine.load(doc, seq).unwrap();
        out.start(renderer).unwrap();
        Rig {
            engine,
            out,
            seen,
            stall_at,
            go,
        }
    }

    /// Renders blocks of `sizes`; the parts the listener was given.
    fn blocks(&mut self, sizes: &[u32]) -> Vec<(u32, BlockInfo)> {
        self.seen.lock().unwrap().clear();
        self.out.run_blocks(sizes.iter().copied());
        std::mem::take(&mut self.seen.lock().unwrap())
    }

    /// The facts of the one part of a small block.
    fn one(&mut self) -> BlockInfo {
        let parts = self.blocks(&[16]);
        assert_eq!(parts.len(), 1);
        parts[0].1
    }

    /// Lets the stalled part go and renders until a block is on time; that
    /// block's first run frame and facts.
    fn recover(&mut self) -> (u64, BlockInfo) {
        self.stall_at.store(NEVER, Ordering::Release);
        self.go.store(true, Ordering::Release);
        for _ in 0..2000 {
            std::thread::sleep(Duration::from_millis(1));
            let (at, was) = (self.out.frames(), self.engine.counters());
            let parts = self.blocks(&[BLOCK]);
            let now = self.engine.counters();
            if (now.busy_blocks, now.deadline_misses) == (was.busy_blocks, was.deadline_misses) {
                return (at, parts.last().unwrap().1);
            }
        }
        panic!("never recovered");
    }
}

/// What a part says about the song: frames, first frame, jumped, wrapped.
fn told(parts: &[(u32, BlockInfo)]) -> Vec<(u32, u64, bool, bool)> {
    parts
        .iter()
        .map(|(n, i)| (*n, i.frame, i.jumped, i.wrapped))
        .collect()
}

/// When run frame `run` is heard from the offline device.
fn heard(run: u64) -> u64 {
    (run as f64 * 1e9 / RATE).round() as u64
}

#[test]
fn the_defaults_are_a_stopped_song_in_four_four() {
    let i = BlockInfo::default();
    assert_eq!((i.run, i.host_time_ns, i.graph_latency), (0, 0, 0));
    assert_eq!((i.bar_start_beats, i.quarters_per_beat), (0.0, 1.0));
    assert_eq!((i.beats_per_bar, i.input_delay), (4, 0));
    assert!(!i.playing && !i.jumped && !i.wrapped);
}

#[test]
fn run_moves_while_stopped() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    let parts = r.blocks(&[512, 100, 512]);
    let runs: Vec<u64> = parts.iter().map(|p| p.1.run).collect();
    assert_eq!(runs, [0, 512, 612]);
    for (_, i) in &parts {
        assert!(!i.playing && !i.jumped);
        assert_eq!((i.frame, i.beats), (0, 0.0));
        assert_eq!(i.host_time_ns, heard(i.run));
    }
}

#[test]
fn run_counts_a_busy_block() {
    let (b, seq) = song(4);
    let mut r = Rig::stalling(b.doc(), seq, 0);
    // The first block misses its deadline, the next two find it running.
    r.blocks(&[512, 512, 100]);
    let c = r.engine.counters();
    assert_eq!((c.deadline_misses, c.busy_blocks), (1, 2));
    let (at, info) = r.recover();
    assert!(at >= 1124);
    assert_eq!(info.run, at);
}

#[test]
fn run_counts_a_block_too_large_to_render() {
    let (b, seq) = song(4);
    let mut cfg = EngineConfig::new(RATE);
    cfg.max_frames = 512;
    let out = OfflineBackend::new(RATE, BLOCK);
    let mut r = Rig::with(b.doc(), seq, true, 0, cfg, out, NEVER);
    let parts = r.blocks(&[512, 2048, 512]);
    assert_eq!(r.engine.counters().xruns, 1);
    let runs: Vec<u64> = parts.iter().map(|p| p.1.run).collect();
    assert_eq!(runs, [0, 2560]);
}

#[test]
fn run_counts_the_rest_of_a_block_cut_short() {
    let (b, seq) = song(4);
    let mut r = Rig::stalling(b.doc(), seq, 512);
    r.engine.set_loop_range(Some((0, 600))).unwrap();
    r.engine.play().unwrap();
    // The second block's first part, 88 frames up to the loop's end,
    // misses its deadline; the other 424 are never played.
    let parts = r.blocks(&[512, 512]);
    assert_eq!(told(&parts), [(512, 0, false, false)]);
    assert_eq!(r.engine.counters().deadline_misses, 1);
    r.stall_at.store(NEVER, Ordering::Release);
    r.go.store(true, Ordering::Release);
    let until = Instant::now() + Duration::from_secs(20);
    let mut parts = Vec::new();
    // The late part's own facts, then the first of the next block.
    while parts.len() < 2 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
        r.out.run_blocks([16]);
        parts = r.seen.lock().unwrap().clone();
    }
    let next = parts[1].1;
    assert_eq!((parts[0].0, parts[0].1.run), (88, 512));
    assert!(next.run >= 1024 && (next.run - 1024) % 16 == 0);
    // The song went on from where the late part left it: at the wrap.
    assert_eq!((next.frame, next.jumped, next.wrapped), (0, true, true));
}

#[test]
fn a_locate_is_a_jump_and_a_wrap_is_marked() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.set_loop_range(Some((100, 1100))).unwrap();
    r.engine.locate_frame(300).unwrap();
    r.engine.play().unwrap();
    // The loop's end is in the middle of the second block.
    let parts = r.blocks(&[512, 512, 512]);
    assert_eq!(
        told(&parts),
        [
            (512, 300, true, false),
            (288, 812, false, false),
            (224, 100, true, true),
            (512, 324, false, false),
        ]
    );
    let third = parts[2].1;
    assert_eq!((third.run, third.host_time_ns), (800, heard(800)));
    assert!((third.beats - 100.0 / 24_000.0).abs() < 1e-9);
    // A Locate onto the loop's end is a Locate, not the loop's own wrap.
    r.engine.locate_frame(1100).unwrap();
    let parts = r.blocks(&[512]);
    assert_eq!(told(&parts), [(512, 100, true, false)]);
}

#[test]
fn a_wrap_between_two_blocks_is_marked_once() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.set_loop_range(Some((0, 1024))).unwrap();
    r.engine.play().unwrap();
    assert_eq!(
        told(&r.blocks(&[512; 4])),
        [
            (512, 0, false, false),
            (512, 512, false, false),
            (512, 0, true, true),
            (512, 512, false, false),
        ]
    );
}

#[test]
fn a_loop_cut_behind_the_playhead_is_a_jump() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.play().unwrap();
    r.blocks(&[512, 512]);
    r.engine.set_loop_range(Some((200, 700))).unwrap();
    assert_eq!(
        told(&r.blocks(&[100, 100])),
        [(100, 200, true, false), (100, 300, false, false)]
    );
}

#[test]
fn a_reload_is_a_jump_only_when_it_moves_the_song() {
    let (mut b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.play().unwrap();
    // 500 frames are 320 ticks: the reload finds the same place.
    r.blocks(&[500]);
    r.engine.load(b.doc(), seq).unwrap();
    assert_eq!(told(&r.blocks(&[100])), [(100, 500, false, false)]);
    // At another tempo the place in the song stays, as another frame.
    b.tempo(seq, &[(0, 60, false)]).unwrap();
    r.engine.load(b.doc(), seq).unwrap();
    assert_eq!(told(&r.blocks(&[100])), [(100, 1200, false, false)]);
    // 1301 frames are between two ticks: the reload moves the song.
    r.blocks(&[1]);
    r.engine.load(b.doc(), seq).unwrap();
    let parts = r.blocks(&[100]);
    assert!(parts[0].1.frame != 1301 && parts[0].1.jumped && !parts[0].1.wrapped);
}

#[test]
fn a_play_that_starts_elsewhere_is_a_jump() {
    let (b, seq) = song(1);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.locate_frame(96_000).unwrap();
    assert!(r.one().jumped, "the Locate, while stopped");
    assert!(!r.one().jumped);
    r.engine.play().unwrap();
    let i = r.one();
    assert_eq!((i.playing, i.frame, i.jumped), (true, 0, true));
    // Stop and Play in place are none.
    r.engine.stop().unwrap();
    assert!(!r.one().jumped);
    r.engine.play().unwrap();
    assert!(!r.one().jumped);
}

#[test]
fn the_songs_end_cuts_the_block() {
    let (b, seq) = song(1);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.locate_frame(95_900).unwrap();
    r.engine.play().unwrap();
    let parts = r.blocks(&[512]);
    let playing: Vec<_> = parts.iter().map(|(n, i)| (*n, i.run, i.playing)).collect();
    assert_eq!(playing, [(100, 0, true), (412, 100, false)]);
}

#[test]
fn without_such_a_plug_in_blocks_are_not_cut() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, false);
    r.engine.set_loop_range(Some((0, 1000))).unwrap();
    r.engine.play().unwrap();
    // The jump in the second block is told with the third.
    assert_eq!(
        told(&r.blocks(&[512; 4])),
        [
            (512, 0, false, false),
            (512, 512, false, false),
            (512, 24, true, true),
            (512, 536, false, false),
        ]
    );
}

#[test]
fn a_reload_keeps_the_wraps_exact() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    r.blocks(&[16]);
    // The running graph's plug-in moves to the new graph.
    r.engine.load(b.doc(), seq).unwrap();
    r.engine.set_loop_range(Some((0, 100))).unwrap();
    r.engine.play().unwrap();
    assert_eq!(
        told(&r.blocks(&[150])),
        [(100, 0, false, false), (50, 0, true, true)]
    );
}

#[test]
fn bars_follow_a_meter_change() {
    let (mut b, seq) = song(8);
    // Two bars of 4/4, then 6/8.
    set_meter(&mut b, seq, &[(0, 4, 4), (2 * BAR, 6, 8)]);
    let mut r = Rig::new(b.doc(), seq, true);
    // Frame, beats, bar line, quarters per beat, beats per bar.
    for (frame, beats, bar, quarters, per_bar) in [
        (0, 0.0, 0.0, 1.0, 4),
        (72_000, 3.0, 0.0, 1.0, 4),
        (96_000, 4.0, 4.0, 1.0, 4),
        (180_000, 7.5, 4.0, 1.0, 4),
        (192_000, 8.0, 8.0, 0.5, 6),
        (252_000, 10.5, 8.0, 0.5, 6),
        (264_000, 11.0, 11.0, 0.5, 6),
    ] {
        r.engine.locate_frame(frame).unwrap();
        let i = r.one();
        assert_eq!((i.beats, i.bar_start_beats), (beats, bar), "{frame}");
        assert_eq!((i.quarters_per_beat, i.beats_per_bar), (quarters, per_bar));
    }
}

#[test]
fn three_eight_has_half_quarters() {
    let (mut b, seq) = song(4);
    set_meter(&mut b, seq, &[(0, 3, 8)]);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.locate_frame(48_000).unwrap();
    let i = r.one();
    assert_eq!((i.quarters_per_beat, i.beats_per_bar), (0.5, 3));
    assert_eq!((i.beats, i.bar_start_beats), (2.0, 1.5));
}

#[test]
fn a_bar_line_is_on_the_frame_its_click_is_on() {
    // At these tempos a bar line falls between two frames.
    for bpm in [61, 133, 287] {
        let (mut b, seq) = song(40);
        b.tempo(seq, &[(0, bpm, false)]).unwrap();
        let mut r = Rig::new(b.doc(), seq, true);
        for bar in 1..40i64 {
            let frame = r.engine.tick_frame(Tick(bar * BAR));
            r.engine.locate_frame(frame).unwrap();
            let i = r.one();
            let line = (bar * 4) as f64;
            assert_eq!(i.bar_start_beats, line, "{bpm} bar {bar}");
            assert!(i.beats >= line && i.beats < line + 0.001);
            r.engine.locate_frame(frame - 1).unwrap();
            let i = r.one();
            assert_eq!(i.bar_start_beats, line - 4.0, "{bpm} before bar {bar}");
            assert!(i.beats < line);
        }
    }
}

#[test]
fn beats_move_evenly() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    r.engine.play().unwrap();
    for (_, i) in r.blocks(&[17; 200]) {
        let frames = i.beats * 24_000.0;
        assert!((frames - i.frame as f64).abs() < 1e-6, "{i:?}");
    }
}

#[test]
fn delays_are_the_devices_less_the_trim_and_the_graphs() {
    let (b, seq) = song(4);
    let out = OfflineBackend::new(RATE, BLOCK).with_input(FakeInput::Loopback(700));
    let cfg = EngineConfig::new(RATE);
    let mut r = Rig::with(b.doc(), seq, true, 64, cfg, out, NEVER);
    let i = r.one();
    assert_eq!((i.input_delay, i.graph_latency), (700, 64));
    r.engine.set_input_trim(100);
    assert_eq!(r.one().input_delay, 600);
    r.engine.set_input_trim(-12);
    assert_eq!(r.one().input_delay, 712);
}

/// The frame of quarter note `quarter`, where the tempo changes from `from`
/// to `to`: the change is up to half a frame after it.
fn change_after_its_frame(b: &mut Builder, seq: SeqId, quarter: i64, from: u32, to: u32) -> u64 {
    b.tempo(seq, &[(0, from, false), (quarter * Q, to, false)])
        .unwrap();
    let exact = quarter as f64 * RATE * 60.0 / f64::from(from);
    let frame = exact.round();
    assert!(frame < exact, "the change rounds down");
    frame as u64
}

#[test]
fn the_first_block_at_a_tempo_change_has_the_new_tempo() {
    // On a bar line, and on another beat.
    for quarter in [9, 8] {
        let (mut b, seq) = song(8);
        let frame = change_after_its_frame(&mut b, seq, quarter, 133, 90);
        let mut r = Rig::new(b.doc(), seq, true);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        // By a Locate.
        r.engine.locate_frame(frame).unwrap();
        let i = r.one();
        assert!(i.jumped && near(i.tempo_bpm, 90.0), "{quarter}: {i:?}");
        assert!((i.beats - quarter as f64).abs() < 1e-4);
        r.engine.locate_frame(frame - 1).unwrap();
        assert!(near(r.one().tempo_bpm, 133.0));
        // By the loop's wrap.
        r.engine
            .set_loop_range(Some((frame, frame + 1000)))
            .unwrap();
        r.engine.locate_frame(frame + 900).unwrap();
        r.engine.play().unwrap();
        let parts = r.blocks(&[512]);
        assert_eq!(
            told(&parts),
            [(100, frame + 900, true, false), (412, frame, true, true)]
        );
        assert!(near(parts[1].1.tempo_bpm, 90.0), "{quarter}: {parts:?}");
    }
}

#[test]
fn without_such_a_plug_in_the_tempo_is_as_it_was() {
    let (mut b, seq) = song(8);
    let frame = change_after_its_frame(&mut b, seq, 8, 133, 90);
    let mut r = Rig::new(b.doc(), seq, false);
    r.engine.locate_frame(frame).unwrap();
    assert!((r.one().tempo_bpm - 133.0).abs() < 1e-6);
}

#[test]
fn bars_reach_back_before_bar_one() {
    let (mut b, seq) = song(4);
    set_meter(&mut b, seq, &[(0, 6, 8)]);
    // A pickup of four quarter notes: more than one bar of 6/8.
    b.run(Command::Sequence(SequenceCmd::SetStartOffset {
        seq,
        offset: Tick(4 * Q),
    }))
    .unwrap();
    let mut r = Rig::new(b.doc(), seq, true);
    for (frame, beats, bar) in [
        (0, -4.0, -6.0),
        (12_000, -3.5, -6.0),
        (24_000, -3.0, -3.0),
        (84_000, -0.5, -3.0),
        (96_000, 0.0, 0.0),
        (168_000, 3.0, 3.0),
    ] {
        r.engine.locate_frame(frame).unwrap();
        let i = r.one();
        assert_eq!((i.beats, i.bar_start_beats), (beats, bar), "{frame}");
        assert_eq!((i.quarters_per_beat, i.beats_per_bar), (0.5, 6));
    }
}

#[test]
fn a_count_in_moves_run_but_not_the_song() {
    let (b, seq) = song(4);
    let mut r = Rig::new(b.doc(), seq, true);
    // From the second bar.
    r.engine.locate_frame(96_000).unwrap();
    assert!(r.one().jumped);
    let mut p = r.engine.begin_play(PlayEnd::Sequence);
    p.set_count_in(Some(CountIn {
        beats: 2,
        per_bar: 4,
        beat_frames: 1000.0,
    }));
    p.wait();
    r.engine.finish_play(p).unwrap();
    // 2000 frames of clicks take four blocks, then the song rolls.
    let parts = r.blocks(&[BLOCK; 6]);
    assert_eq!(parts.len(), 6);
    for (k, (_, i)) in parts.iter().enumerate() {
        let k = k as u64;
        assert_eq!(i.run, 16 + k * 512);
        assert_eq!(i.playing, k >= 4, "block {k}");
        assert_eq!(i.frame, 96_000 + k.saturating_sub(4) * 512);
        assert_eq!(i.bar_start_beats, 4.0);
        assert!(!i.jumped && !i.wrapped, "block {k}");
    }
    assert_eq!(parts[4].1.beats, 4.0);
}

/// What the listener on each of `strips` is told of its own place.
fn places(b: &mut Builder, seq: SeqId, strips: &[StripId], spec: InputSpec) -> Vec<(u64, u64)> {
    for (i, s) in strips.iter().enumerate() {
        let plugin = TestInserts::plugin(&format!("listener{i}"));
        b.insert(*s, plugin).unwrap();
    }
    let all: Vec<Seen> = strips.iter().map(|_| Seen::default()).collect();
    const LISTENER: &str = "vizdaw.test:listener";
    struct Each(Vec<Seen>, TestInserts);
    impl InsertFactory for Each {
        fn make(&mut self, s: &PluginSlot, r: f64, n: u32) -> Result<Box<dyn EffectNode>, String> {
            let Some(i) = s.plugin.id.strip_prefix(LISTENER) else {
                return self.1.make(s, r, n);
            };
            Ok(Box::new(Listener {
                seen: Arc::clone(&self.0[i.parse::<usize>().unwrap()]),
                exact: false,
                latency: 0,
                stall_at: Arc::new(AtomicU64::new(NEVER)),
                go: Arc::default(),
            }))
        }
    }
    let sinks = Box::new(OfflineSinks::new(64));
    let (mut engine, renderer) = Engine::new(EngineConfig::new(RATE), sinks).unwrap();
    engine.set_insert_factory(Box::new(Each(all.clone(), TestInserts::new())));
    engine.set_inputs(spec);
    engine.load(b.doc(), seq).unwrap();
    let mut out = OfflineBackend::new(RATE, BLOCK);
    out.start(renderer).unwrap();
    out.run_blocks([64, 64]);
    all.iter()
        .map(|seen| {
            let i = seen.lock().unwrap().last().unwrap().1;
            (i.arrival, i.live_lead)
        })
        .collect()
}

#[test]
fn an_insert_is_told_where_it_is_and_how_far_its_live_input_reads_ahead() {
    // Three tracks: 100 frames of latency on the first, 40 on the second. All
    // go to a bus with 7 more, but the third.
    let make = || {
        let mut b = Builder::new();
        let (seq, one) = b.sequence("Song", "One", None).unwrap();
        let lanes = [
            one,
            b.lane(seq, "Two", None).unwrap(),
            b.lane(seq, "Three", None).unwrap(),
        ];
        let mut paths = Vec::new();
        for (i, lane) in lanes.into_iter().enumerate() {
            let add = RoutingCmd::AddOutput {
                name: format!("Out {i}"),
                reference: "audio:1-2".into(),
            };
            let made = b.run(Command::Routing(add)).unwrap();
            let path = made.created.iter().find_map(|id| match id {
                AnyId::Output(o) => Some(*o),
                _ => None,
            });
            paths.push(path.unwrap());
            let output = path;
            b.run(Command::Lane(LaneCmd::SetOutput { seq, lane, output }))
                .unwrap();
        }
        let strips: Vec<StripId> = paths
            .iter()
            .map(|p| b.strip_of(StripKind::AudioPath(*p)).unwrap())
            .collect();
        let bus = b.bus("Bus").unwrap();
        for (strip, latency) in [(strips[0], 100), (strips[1], 40), (bus, 7)] {
            let plugin = TestInserts::plugin(&format!("gain=1,latency={latency}"));
            b.insert(strip, plugin).unwrap();
        }
        for strip in &strips[..2] {
            let output = Output::Bus(bus);
            b.mixer(MixerCmd::SetOutput {
                strip: *strip,
                output,
            })
            .unwrap();
        }
        let master = b.doc().mixer().master();
        let all = vec![strips[0], strips[1], strips[2], bus, master];
        (b, seq, all, lanes, paths)
    };
    let told = |live: &[usize], closed: Option<usize>| {
        let (mut b, seq, strips, lanes, paths) = make();
        if let Some(i) = closed {
            let (strip, gain_db) = (strips[i], GAIN_FLOOR_DB);
            b.mixer(MixerCmd::SetGain { strip, gain_db }).unwrap();
        }
        let monitor = live.iter().map(|i| MonitorRoute {
            lane: lanes[*i],
            path: paths[*i],
            left: 0,
            right: 0,
            mode: MonitorMode::Input,
            armed: false,
        });
        let spec = InputSpec {
            monitor: monitor.collect(),
            ..InputSpec::default()
        };
        places(&mut b, seq, &strips, spec)
    };
    // The song comes to a strip's last insert as late as the slowest way
    // there, so that all of it comes together.
    let arrive = [100, 100, 107, 107, 107];
    let leads_with = |live: &[usize], closed| {
        let told = told(live, closed);
        let (at, leads): (Vec<u64>, Vec<u64>) = told.into_iter().unzip();
        assert_eq!(at, arrive, "{live:?}");
        leads
    };
    let leads = |live: &[usize]| leads_with(live, None);
    assert_eq!(leads(&[]), [0, 0, 0, 0, 0]);
    // The first strip needs all of the time.
    assert_eq!(leads(&[0]), [0, 0, 0, 0, 0]);
    assert_eq!(leads(&[1]), [0, 60, 0, 60, 60]);
    assert_eq!(leads(&[2]), [0, 0, 107, 0, 107]);
    // Its own first, then the first in the graph.
    assert_eq!(leads(&[2, 1]), [0, 60, 107, 60, 60]);
    assert_eq!(leads(&[0, 1, 2]), [0, 60, 107, 0, 0]);
    // One with its fader all the way down is not heard further on.
    assert_eq!(leads_with(&[0, 1], Some(0)), [0, 60, 0, 60, 60]);
}
