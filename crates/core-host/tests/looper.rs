//! The hosted looper (looper plan Task 7): its loops outlive restarts, moves
//! and removals, presses land at their time, and memory is there before it
//! is needed.
//!
//! The song plays at 120 BPM in 4/4 unless a test says otherwise, so two
//! seconds are a bar.

use core_dsp::looper::{
    CHUNK_FRAMES, LayerFacts, LayerPcm, LengthSpec, LoopId, LoopSource, LoopState, MAX_LAYERS,
    Press, Unit,
};
use core_engine::backend::{AudioBackend, BlockInfo, StereoBuf};
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, demo_document};
use core_engine::graph::{EffectNode, PORT_FADE_SECONDS};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_host::adapt::PluginEffect;
use core_host::builtin::looper::{
    LOOPER_ID, LayerChunk, LayerSound, LoopStore, LooperInstance, StoreEvent, layer_at_rate,
    longest_loop, looper_ref,
};
use core_host::builtin::{builtin_ref, category_word};
use core_host::catalog::builtin_rows;
use core_host::queue::param_queues;
use core_host::{AudioProcessor, ParamOut, PluginHost, PluginInstance, ProcessCtx};
use core_model::command::looper::{LooperCmd, NewLoop};
use core_model::command::{Command, MixerCmd, NewMedia};
use core_model::document::Document;
use core_model::ids::{MediaId, PluginInstanceId, SeqId, StripId};
use core_model::looper::{LOOPER_SECONDS, LoopLayer, LoopRow, LoopSet, LoopUnit};
use core_model::mixer::StripKind;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

use LoopId::{One, Two};

const SR: f64 = 48_000.0;
/// The host time of run frame 0 (any but 0).
const EPOCH: f64 = 5e9;

/// The song's side: its loops, and the audio of their layers.
struct Song {
    set: LoopSet,
    media: BTreeMap<MediaId, Arc<LayerPcm>>,
    /// Chunks whose layer is not finished.
    open: Vec<LayerChunk>,
    /// Every event but finished layers.
    other: Vec<StoreEvent>,
    /// Every finished layer: its token, loop, frames, rate and facts.
    done: Vec<(u32, LoopId, u64, f64, LayerFacts)>,
    /// A loop's first layer takes the place of the loop the song has, as if
    /// that had been cleared; else it goes on top.
    replaces: bool,
    /// An overdub may be a part of a round: chunks of it can be missing.
    parts: bool,
}

impl Song {
    /// Two empty loops, each counted in beats.
    fn new() -> Song {
        let mut set = LoopSet::new(SeqId(0));
        for row in &mut set.loops {
            row.unit = LoopUnit::Beats;
        }
        Song {
            set,
            media: BTreeMap::new(),
            open: Vec::new(),
            other: Vec::new(),
            done: Vec::new(),
            replaces: false,
            parts: false,
        }
    }

    fn show(&self, store: &LoopStore) {
        store.show(&self.set, &|id| {
            self.media.get(&id).map(|pcm| LayerSound::new(pcm))
        });
    }

    /// What the app does on idle: takes finished layers into the song.
    fn idle(&mut self, store: &LoopStore) {
        let events = store.events();
        self.open.extend(store.chunks());
        let mut changed = false;
        for e in events {
            let StoreEvent::LayerDone {
                token,
                loop_,
                frames,
                rate,
                facts,
            } = e
            else {
                self.other.push(e);
                continue;
            };
            let n = frames as usize;
            let (mut left, mut right) = (vec![0.0; n], vec![0.0; n]);
            let mut seen = BTreeSet::new();
            self.open.retain(|c| {
                if c.token != token {
                    return true;
                }
                assert_eq!((c.loop_, c.rate), (loop_, rate), "chunk of {token}");
                assert!(seen.insert(c.index), "chunk {} of {token} twice", c.index);
                let at = c.index as usize * CHUNK_FRAMES;
                let m = CHUNK_FRAMES.min(n.saturating_sub(at));
                left[at..at + m].copy_from_slice(&c.chunk.left[..m]);
                right[at..at + m].copy_from_slice(&c.chunk.right[..m]);
                false
            });
            let all: BTreeSet<u32> = (0..n.div_ceil(CHUNK_FRAMES) as u32).collect();
            assert!(seen.is_subset(&all), "the chunks of {token}");
            assert!(self.parts || seen == all, "{seen:?} of {token}");
            let media = MediaId(u64::from(token));
            let pcm = LayerPcm { left, right, rate };
            assert!(self.media.insert(media, Arc::new(pcm)).is_none());
            // As the song's own command does it.
            let row = &mut self.set.loops[usize::from(loop_ == Two)];
            if self.replaces && facts.first {
                row.layers.clear();
            }
            if row.layers.is_empty() {
                row.beats = facts.beats;
                row.frames_exact = facts.frames_exact;
                row.rate = rate;
                row.bpm = facts.bpm;
                row.beats_per_bar = facts.beats_per_bar;
                row.offset_beats = facts.offset_beats;
                row.on = true;
            } else {
                row.layers.truncate(usize::from(row.shown));
            }
            row.layers.push_back(LoopLayer {
                media,
                speed: facts.speed,
                reversed: facts.reversed,
            });
            row.shown = row.layers.len() as u16;
            store.landed(token, Some(media));
            self.done.push((token, loop_, frames, rate, facts));
            changed = true;
        }
        if changed {
            self.show(store);
        }
    }

    /// The first layer that came out goes into a real song.
    fn goes_in(&self) {
        let (_, _, frames, rate, facts) = &self.done[0];
        into_a_song(*frames, *rate, facts);
    }

    fn full(&self) -> usize {
        let full = |e: &&StoreEvent| matches!(e, StoreEvent::Full(_));
        self.other.iter().filter(full).count()
    }
}

/// Makes a layer the first of a loop with the song's own command.
fn into_a_song(frames: u64, rate: f64, facts: &LayerFacts) {
    let mut b = Builder::new();
    let (seq, _) = b.sequence("S", "Track", None).unwrap();
    let master = b.doc().mixer().master();
    let slot = b.insert(master, looper_ref()).unwrap();
    let done = b.run(Command::Looper(LooperCmd::AddLayer {
        slot,
        seq,
        loop_: 0,
        media: NewMedia {
            path: "Media/Loops/Loop 1.caf".into(),
            sample_rate: rate as u32,
            channels: 2,
            length_frames: frames,
            content_hash: "hash".into(),
            name: "Loop 1".into(),
        },
        row: NewLoop {
            unit: LoopUnit::Free,
            count: 0,
            beats: facts.beats,
            frames_exact: facts.frames_exact,
            rate,
            bpm: facts.bpm,
            beats_per_bar: facts.beats_per_bar,
            offset_beats: facts.offset_beats,
            on: true,
            speed: facts.speed,
            reversed: facts.reversed,
        },
    }));
    assert!(done.is_ok(), "{frames} frames at {rate}: {:?}", done.err());
}

/// A looper on a strip, without an engine: the input is a function of the
/// time in seconds.
struct Rig {
    store: Arc<LoopStore>,
    inst: LooperInstance,
    proc: Option<Box<dyn AudioProcessor>>,
    rate: f64,
    block: usize,
    /// Device frames so far, at `rate`.
    run: u64,
    /// The time of run frame 0.
    since: f64,
    playing: bool,
    bpm: f64,
    /// The song's place at time 0, in beats.
    beats: f64,
    /// The song's own frame where it was started last, if it says one.
    frame: Option<u64>,
    /// The run frame there.
    started: u64,
    input: fn(f64) -> f32,
    song: Song,
    /// Whether the main thread idles after each block.
    idles: bool,
    /// As the device and the graph say.
    input_delay: i64,
    /// What a block says of the device and the graph besides.
    delays: Box<dyn Fn(&mut BlockInfo)>,
    /// Which loops have an edge of their own, as a mask.
    routed: u8,
    /// What came out of those ports. A block of a silent port is all 0.
    ports: [Vec<f32>; 2],
}

/// A tone for each beat of the first bar, then silence.
fn four_tones(t: f64) -> f32 {
    if (0.0..2.0).contains(&t) {
        let beat = (t * 2.0).floor();
        (0.4 * (TAU * (200.0 + 100.0 * beat) * t).sin()) as f32
    } else {
        0.0
    }
}

/// Never the same again, never silent, and slow enough to compare between
/// rates.
fn sweep(t: f64) -> f32 {
    (0.4 * (TAU * (100.0 * t + 20.0 * t * t)).sin()) as f32
}

impl Rig {
    fn new(input: fn(f64) -> f32) -> Rig {
        Rig::with(input, LoopStore::new())
    }

    fn with(input: fn(f64) -> f32, store: LoopStore) -> Rig {
        let store = Arc::new(store);
        let song = Song::new();
        song.show(&store);
        let mut rig = Rig {
            inst: LooperInstance::new(Arc::clone(&store)),
            store,
            proc: None,
            rate: SR,
            block: 480,
            run: 0,
            since: 0.0,
            playing: true,
            bpm: 120.0,
            beats: 0.0,
            frame: None,
            started: 0,
            input,
            song,
            idles: true,
            input_delay: 0,
            delays: Box::new(|_| ()),
            routed: 0,
            ports: [Vec::new(), Vec::new()],
        };
        rig.start();
        rig
    }

    fn start(&mut self) {
        let proc = self.inst.activate(self.rate, self.block as u32).unwrap();
        assert!(proc.needs_exact_wraps());
        self.proc = Some(proc);
        wait_for(|| !self.store.is_converting());
    }

    fn stop(&mut self) {
        self.inst.deactivate(self.proc.take().unwrap());
    }

    /// The device stops and starts at another rate: its frames count from 0.
    fn restart_at(&mut self, rate: f64) {
        self.stop();
        self.since = self.now();
        self.run = 0;
        self.rate = rate;
        self.start();
    }

    /// The device comes back at `rate` after `seconds` away.
    fn come_back(&mut self, seconds: f64, rate: f64) {
        self.since = self.now() + seconds;
        self.run = 0;
        self.rate = rate;
        self.start();
    }

    /// The song starts or stops where it stands.
    fn play(&mut self, on: bool) {
        let by = self.now() * 2.0;
        self.beats += if on { -by } else { by };
        self.started = self.run;
        self.playing = on;
    }

    fn is_recording(&self, id: LoopId) -> bool {
        use LoopState::{Finishing, Overdubbing, Recording, Waiting};
        let state = self.state(id);
        matches!(state, Waiting | Recording | Finishing | Overdubbing)
    }

    fn now(&self) -> f64 {
        self.since + self.run as f64 / self.rate
    }

    fn info(&self) -> BlockInfo {
        let beats = if self.playing {
            self.beats + self.now() * self.bpm / 60.0
        } else {
            self.beats
        };
        let mut info = BlockInfo {
            playing: self.playing,
            beats,
            bar_start_beats: (beats / 4.0 + 1e-9).floor() * 4.0,
            tempo_bpm: self.bpm,
            frame: self.frame.map_or(0, |at| at + self.run - self.started),
            run: self.run,
            host_time_ns: self.ns(self.now()),
            input_delay: self.input_delay,
            ..BlockInfo::default()
        };
        (self.delays)(&mut info);
        info
    }

    fn ns(&self, t: f64) -> u64 {
        (EPOCH + t * 1e9).round() as u64
    }

    fn press(&self, p: Press, t: f64) {
        assert!(self.store.press(p, self.ns(t)));
    }

    /// Runs until time `t`; what the loops added to the input.
    fn to(&mut self, t: f64) -> Vec<f32> {
        let end = ((t - self.since) * self.rate).round() as u64;
        let mut wet = Vec::new();
        while self.run < end {
            let n = self.block.min((end - self.run) as usize);
            let info = self.info();
            let dry: Vec<f32> = (0..n)
                .map(|i| (self.input)(self.since + (self.run + i as u64) as f64 / self.rate))
                .collect();
            let mut input: Vec<Box<[f32]>> = vec![dry.clone().into(), dry.clone().into()];
            let mut out: Vec<Box<[f32]>> = vec![vec![0.0; n].into(), vec![0.0; n].into()];
            let mut none = ParamOut::default();
            let mut ctx = ProcessCtx {
                frames: n as u32,
                input: &mut input,
                sidechain: &mut [],
                outputs: &mut out,
                events: &[],
                params_in: &[],
                params_out: &mut none,
                transport: &info,
                sidechain_routed: false,
            };
            let proc = self.proc.as_mut().unwrap();
            proc.set_ports(self.routed);
            proc.process(&mut ctx);
            for (k, port) in self.ports.iter_mut().enumerate() {
                port.extend(read(&mut |buf| proc.read_port(k as u16, buf, n), n));
            }
            wet.extend(out[0].iter().zip(&dry).map(|(o, d)| o - d));
            self.run += n as u64;
            if self.idles {
                self.song.idle(&self.store);
                // The song's time here is faster than the store's thread.
                wait_for(|| !self.store.is_converting());
            }
        }
        wet
    }

    /// Frames in which nothing happens to the looper: they were skipped.
    fn skip(&mut self, seconds: f64) {
        self.run += (seconds * self.rate).round() as u64;
    }

    /// The device stops and starts at the same rate: its frames count from 0
    /// again.
    fn restart(&mut self) {
        self.restart_at(self.rate);
    }

    /// The user undoes or redoes layers of Loop 1.
    fn shown(&mut self, shown: u16) {
        self.song.set.loops[0].shown = shown;
        self.song.show(&self.store);
    }

    /// The user clears Loop 1.
    fn clear(&mut self) {
        self.press(Press::Clear(One), self.now());
        self.song.set.loops[0] = LoopRow {
            unit: LoopUnit::Beats,
            ..LoopRow::default()
        };
        self.song.show(&self.store);
    }

    /// Records Loop 1, or an overdub on it, from beat to beat.
    fn take(&mut self, from: f64, to: f64) {
        self.to(from);
        self.press(Press::Loop(One), from);
        self.to(to);
        self.press(Press::Loop(One), to);
    }

    /// After a while the engine has just the layers the song has, and plays
    /// those of them that it shows: `level` in all.
    fn assert_as_the_song(&mut self, level: f32, what: &str) {
        let end = (self.now() / 2.0).ceil() * 2.0 + 4.0;
        self.to(end);
        let row = self.song.set.loops[0].clone();
        let view = self.store.view().loops[0];
        assert_eq!(view.shown, row.shown, "{what}: shown");
        assert!(usize::from(view.layers) >= row.layers.len(), "{what}");
        let wet = self.to(end + 2.0);
        let middle = wet[(0.9 * self.rate) as usize];
        assert!(
            (middle - level).abs() < 1e-3,
            "{what}: {middle}, not {level}"
        );
    }

    fn state(&self, id: LoopId) -> LoopState {
        self.store.view().loops[usize::from(id == Two)].state
    }

    /// Records Loop 1 over the first bar and takes it into the song.
    fn one_bar(input: fn(f64) -> f32) -> Rig {
        let mut rig = Rig::new(input);
        rig.press(Press::Loop(One), 0.0);
        rig.wait_for_spares();
        rig.to(2.0);
        rig.press(Press::Loop(One), 2.0);
        rig.to(4.0);
        assert_eq!(rig.state(One), LoopState::Playing);
        assert_eq!(rig.song.done.len(), 1);
        rig
    }

    /// Presses Loop 1 at 0 s and waits until the store is ready for it.
    fn wait_and_press(&self) {
        self.press(Press::Loop(One), 0.0);
        self.wait_for_spares();
    }

    fn wait_for_spares(&self) {
        wait_for(|| self.store.spare_chunks() == 8);
    }
}

fn wait_for(ready: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < until, "nothing came");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// What a port hands over for a block of `n` frames.
fn read(port: &mut dyn FnMut(&mut StereoBuf) -> bool, n: usize) -> Vec<f32> {
    let mut buf = StereoBuf::new(n as u32 + 1);
    buf.left.fill(9.0);
    buf.right.fill(9.0);
    let some = port(&mut buf);
    assert_eq!((buf.left[n], buf.right[n]), (9.0, 9.0), "past its frames");
    assert_eq!(buf.left, buf.right);
    if some {
        return buf.left[..n].to_vec();
    }
    assert!(buf.left.iter().all(|s| *s == 9.0), "nothing written");
    vec![0.0; n]
}

/// `wet`, from time `from` on at `rate`, is what `source` gave in the first
/// bar, repeated. The blends at the tones' joins are left out.
fn assert_loops(wet: &[f32], from: f64, rate: f64, off: f32) {
    assert!(!wet.is_empty());
    for (i, w) in wet.iter().enumerate() {
        let t = (from + i as f64 / rate) % 2.0;
        let near = (t * 2.0).fract();
        if !(0.05..0.75).contains(&near) {
            continue;
        }
        let want = four_tones(t);
        assert!((w - want).abs() < off, "at {t}: {w}, not {want}");
    }
}

#[test]
fn loops_survive_a_restart() {
    let mut rig = Rig::one_bar(four_tones);
    assert_loops(&rig.to(6.3), 4.0, SR, 1e-3);
    // Another block size: the same engine plays on.
    rig.stop();
    rig.block = 1_024;
    rig.start();
    let view = rig.store.view();
    assert_eq!(view.loops[0].len_beats, Some(4));
    assert_loops(&rig.to(9.1), 6.3, SR, 1e-3);
    // Another rate: resampled, as long in beats, on the beat.
    rig.restart_at(44_100.0);
    let wet = rig.to(14.0);
    assert_loops(&wet[500..], 9.1 + 500.0 / 44_100.0, 44_100.0, 0.03);
    let view = rig.store.view().loops[0];
    assert_eq!((view.len_beats, view.frames), (Some(4), 88_200));
    assert_eq!((view.layers, view.state), (1, LoopState::Playing));
    // And back.
    rig.restart_at(SR);
    let wet = rig.to(18.0);
    assert_loops(&wet[500..], 14.0 + 500.0 / SR, SR, 0.03);
    assert_eq!(rig.song.done.len(), 1, "no layer came twice");
}

#[test]
fn loops_that_rest_wait_for_a_press_or_the_songs_play() {
    // The effect may go on with the processor it had, or start again.
    for starts_again in [false, true] {
        // Whether the song plays when the blocks come again.
        for plays in [false, true] {
            let mut rig = Rig::one_bar(four_tones);
            rig.to(4.7);
            assert!(rig.store.rest());
            let view = rig.store.view().loops[0];
            assert_eq!((view.state, view.on), (LoopState::Stopped, true));
            if starts_again {
                rig.restart();
            }
            if !plays {
                rig.play(false);
            }
            let wet = rig.to(6.0);
            if plays {
                // As the song's Play does.
                assert_eq!(rig.state(One), LoopState::Playing);
                continue;
            }
            assert!(wet.iter().all(|w| *w == 0.0), "it is silent");
            assert_eq!(rig.state(One), LoopState::Stopped);
            rig.press(Press::Loop(One), 6.0);
            rig.to(6.6);
            assert_eq!(rig.state(One), LoopState::Playing);
            assert_eq!(rig.song.done.len(), 1, "no layer came twice");
        }
    }
}

#[test]
fn a_loop_of_another_length_than_the_bar_comes_back_on_its_beat() {
    // Three beats, restarted in the second round.
    let mut rig = Rig::new(four_tones);
    rig.press(Press::Loop(One), 0.0);
    rig.wait_for_spares();
    rig.to(1.5);
    rig.press(Press::Loop(One), 1.5);
    rig.to(5.2);
    rig.restart_at(44_100.0);
    let wet = rig.to(9.0);
    let from = 5.2;
    for (i, w) in wet.iter().enumerate().skip(500) {
        let t = (from + i as f64 / 44_100.0) % 1.5;
        if (0.05..0.75).contains(&(t * 2.0).fract()) {
            assert!((w - four_tones(t)).abs() < 0.03, "at {t}");
        }
    }
}

#[test]
fn half_and_reversed_layers_survive_another_rate() {
    let mut rig = Rig::one_bar(four_tones);
    rig.song.set.loops[0].half = true;
    rig.song.set.loops[0].reverse = true;
    rig.song.show(&rig.store);
    let before = rig.to(8.0);
    assert!(before.iter().any(|x| x.abs() > 0.1));
    rig.restart_at(44_100.0);
    let view = rig.store.view().loops[0];
    rig.to(8.1);
    assert_eq!(view.len_beats, Some(8), "as it sounds");
    // Two rounds of four seconds: each is the round before the restart.
    let mut now = rig.to(16.0);
    now.drain(..now.len() - 4 * 44_100);
    let mut differs = 0;
    for (i, w) in now.iter().enumerate() {
        let t = i as f64 / 44_100.0;
        if !(0.05..0.75).contains(&t.fract()) {
            continue;
        }
        let at = t * SR;
        let k = at as usize;
        let want = before[k] + (before[k + 1] - before[k]) * at.fract() as f32;
        differs += usize::from((w - want).abs() > 0.03);
    }
    assert_eq!(differs, 0);
}

/// Whether a finished layer of Loop 1 may come, of Loop 2.
fn may_come(rig: &Rig) -> (bool, bool) {
    (rig.store.may_come(One), rig.store.may_come(Two))
}

#[test]
fn the_store_knows_whether_a_layer_may_still_come() {
    let mut rig = Rig::new(four_tones);
    assert_eq!(may_come(&rig), (false, false));
    rig.press(Press::Loop(One), 0.0);
    // Not taken yet: it could be of either loop.
    assert_eq!(may_come(&rig), (true, true));
    rig.wait_for_spares();
    rig.to(1.0);
    assert_eq!(may_come(&rig), (true, false), "it records");
    rig.store.chunks();
    assert!(!rig.store.is_due(One), "and has not ended");
    rig.to(2.0);
    rig.idles = false;
    rig.press(Press::Loop(One), 2.0);
    rig.to(2.1);
    assert_eq!(rig.state(One), LoopState::Playing);
    rig.store.chunks();
    assert_eq!(may_come(&rig), (true, false), "it is not announced");
    assert!(rig.store.is_due(One));
    rig.to(4.0);
    assert!(may_come(&rig).0, "nobody has taken it");
    let events = rig.store.events();
    assert!(may_come(&rig).0, "nor its sound");
    rig.store.chunks();
    assert!(!rig.store.may_come(One) && !rig.store.is_due(One));
    let done = |e: &StoreEvent| matches!(e, StoreEvent::LayerDone { .. });
    assert!(events.iter().any(done));
}

#[test]
fn a_take_is_ended_while_the_blocks_stand_still() {
    // The closing press was carried out, still waits, or was never made.
    for closed in 0..3 {
        let mut rig = Rig::new(sweep);
        rig.press(Press::Loop(One), 0.0);
        rig.wait_for_spares();
        rig.to(2.0);
        if closed < 2 {
            rig.press(Press::Loop(One), 2.0);
        }
        if closed == 0 {
            rig.to(2.05);
        }
        assert!(rig.store.finish());
        assert!(!rig.store.may_come(Two), "{closed}: no press waits");
        rig.song.idle(&rig.store);
        assert_eq!(rig.song.done.len(), 1, "{closed}");
        assert_eq!(rig.song.done[0].2, 96_000, "{closed}");
        assert!(!rig.store.may_come(One));
        // The effect was there all the time, and goes on.
        rig.skip(1.2);
        rig.to(rig.now() + 1.0);
        assert_eq!(rig.state(One), LoopState::Playing);
        assert_eq!(rig.song.done.len(), 1, "not once more");
    }
}

#[test]
fn a_loop_keeps_its_time_when_a_take_is_ended_in_a_gap() {
    // Counted in beats or free, with the song or without it.
    for (unit, playing) in [
        (LoopUnit::Beats, true),
        (LoopUnit::Free, true),
        (LoopUnit::Free, false),
    ] {
        for away in [0.3, 1.7, 5.0] {
            let mut rig = Rig::new(four_tones);
            rig.playing = playing;
            rig.song.set.loops[0].unit = unit;
            rig.song.show(&rig.store);
            rig.press(Press::Loop(One), 0.0);
            rig.wait_for_spares();
            rig.to(2.0);
            rig.press(Press::Loop(One), 2.0);
            rig.to(4.5);
            rig.press(Press::Loop(Two), 4.5);
            rig.to(5.0);
            assert_eq!(rig.state(Two), LoopState::Recording);
            rig.skip(away / 2.0);
            assert!(rig.store.finish());
            rig.song.idle(&rig.store);
            assert_eq!(rig.song.done.len(), 2);
            // Loop 2 is silent, to hear Loop 1 alone.
            rig.song.set.loops[1].level_db = -144.0;
            rig.song.show(&rig.store);
            rig.skip(away / 2.0);
            rig.to(rig.now() + 0.2);
            let from = rig.now();
            let wet = rig.to(from + 2.0);
            assert_loops(&wet, from, SR, 0.02);
        }
    }
}

#[test]
fn a_stop_and_a_clear_made_in_a_gap_are_carried_out_there() {
    for press in [Press::Stop, Press::Clear(One), Press::ClearAll] {
        let mut rig = Rig::one_bar(sweep);
        rig.take(4.0, 6.0);
        rig.to(6.05);
        rig.press(press, rig.now());
        assert!(rig.store.finish());
        let cleared = press != Press::Stop;
        let want = if cleared {
            LoopState::Empty
        } else {
            LoopState::Stopped
        };
        assert_eq!(rig.state(One), want, "at once");
        assert!(!rig.store.may_come(Two));
        // The overdub comes all the same.
        rig.song.idle(&rig.store);
        assert_eq!(rig.song.done.len(), 2);
        if cleared {
            rig.song.set.loops[0].layers.clear();
            rig.song.set.loops[0].shown = 0;
            rig.song.set.loops[0].on = false;
            rig.song.show(&rig.store);
        }
        rig.skip(0.5);
        let wet = rig.to(rig.now() + 3.0);
        assert!(wet.iter().all(|x| x.abs() < 1e-3));
        assert_eq!(rig.state(One), want);
    }
}

#[test]
fn a_restart_while_recording_keeps_what_was_played() {
    // It ends there, as if pressed, and plays.
    for new in [SR, 44_100.0] {
        let mut rig = Rig::new(sweep);
        rig.song.set.loops[0].unit = LoopUnit::Free;
        rig.song.show(&rig.store);
        rig.press(Press::Loop(One), 0.0);
        rig.wait_for_spares();
        rig.to(1.2);
        rig.restart_at(new);
        rig.to(1.3);
        rig.song.idle(&rig.store);
        let (_, id, frames, rate, facts) = rig.song.done[0];
        assert_eq!((id, frames, rate), (One, 57_600, SR));
        assert!(facts.first);
        let media = rig.song.set.loops[0].layers[0].media;
        let pcm = &rig.song.media[&media];
        for (i, x) in pcm.left.iter().enumerate().skip(6_000).take(45_000) {
            assert!((x - sweep(i as f64 / SR)).abs() < 1e-3, "frame {i}");
        }
        assert_eq!(rig.state(One), LoopState::Playing);
        assert!(rig.to(3.0).iter().any(|x| x.abs() > 0.1));
    }
}

/// How far Loop 2 is ahead of Loop 1, in seconds: `lens` are their lengths.
fn apart(rig: &Rig, lens: [f64; 2]) -> f64 {
    let loops = rig.store.view().loops;
    let [one, two] = [0, 1].map(|i| f64::from(loops[i].position) * lens[i]);
    two - one
}

/// The device or its rate changes, off the beat: the two loops go on as they
/// lay against each other, in tempo or not, with the song or without it.
#[test]
fn a_restart_leaves_the_loops_in_their_place_to_each_other() {
    // The song stopped, at the loops' tempo, and at another.
    for (playing, bpm) in [(false, 120.0), (true, 120.0), (true, 97.0)] {
        for new in [SR, 44_100.0, 96_000.0] {
            for (after, overdub) in [(0.13, false), (0.71, false), (1.27, true), (2.6, false)] {
                let what = format!("{playing} {bpm} {new} {after} {overdub}");
                let mut rig = Rig::new(sweep);
                // Only the places count, not what a slow disk leaves out.
                rig.song.parts = true;
                rig.playing = playing;
                rig.press(Press::Loop(One), 0.0);
                rig.wait_for_spares();
                rig.to(2.0);
                rig.press(Press::Loop(One), 2.0);
                rig.to(4.5);
                rig.press(Press::Loop(Two), 4.5);
                rig.to(7.5);
                rig.press(Press::Loop(Two), 7.5);
                rig.to(9.0);
                assert_eq!(rig.song.done.len(), 2, "{what}");
                // The song goes on from here at its other tempo.
                rig.beats += rig.now() * (rig.bpm - bpm) / 60.0;
                rig.bpm = bpm;
                rig.to(10.0);
                if overdub {
                    rig.press(Press::Loop(One), 10.0);
                }
                rig.to(10.0 + after);
                let lens = [2.0, 3.0];
                let before = apart(&rig, lens);
                rig.restart_at(new);
                rig.to(rig.now() + 0.1);
                let moved = apart(&rig, lens) - before;
                // By whole rounds of either.
                let whole = (-6..=6).any(|k| (moved - f64::from(k)).abs() < 1e-4);
                assert!(whole, "{what}: moved {moved} s");
                assert_eq!(rig.state(One), LoopState::Playing, "{what}");
                assert_eq!(rig.state(Two), LoopState::Playing, "{what}");
            }
        }
    }
}

#[test]
fn a_removed_looper_gives_what_it_recorded() {
    let mut rig = Rig::new(sweep);
    rig.press(Press::Loop(One), 0.0);
    rig.wait_for_spares();
    rig.to(1.0);
    rig.stop();
    assert!(rig.store.finish());
    rig.song.idle(&rig.store);
    assert_eq!(rig.song.done.len(), 1);
    assert_eq!(rig.song.done[0].2, 48_000);
}

#[test]
fn a_press_lands_at_its_time() {
    let record = |late: f64| {
        let mut rig = Rig::new(sweep);
        rig.song.set.loops[0].unit = LoopUnit::Free;
        rig.song.show(&rig.store);
        rig.block = 48;
        rig.to(1.0 + late);
        rig.press(Press::Loop(One), 1.0);
        rig.to(2.5 + late);
        rig.press(Press::Loop(One), 2.5);
        rig.to(4.0);
        assert_eq!(rig.song.done.len(), 1);
        let media = rig.song.set.loops[0].layers[0].media;
        Arc::clone(&rig.song.media[&media])
    };
    let on_time = record(0.0);
    assert_eq!(on_time.left.len(), 72_000);
    assert!((on_time.left[10_000] - sweep(1.0 + 10_000.0 / SR)).abs() < 1e-3);
    for late in [0.003, 0.016, 0.090] {
        assert_eq!(record(late).left, on_time.left, "{late} s late");
    }
}

/// Records from the press on, a second of audio at a time, with an idle
/// every 16 ms of it. A second of audio takes a moment here, so the store's
/// thread is given the time it has in life.
fn record_long(rig: &mut Rig, seconds: u32) {
    rig.block = 768;
    let from = rig.now();
    for s in 1..=seconds {
        rig.to(from + f64::from(s));
        if rig.song.full() == 0 {
            let until = Instant::now() + Duration::from_secs(1);
            while rig.store.spare_chunks() < 8 && Instant::now() < until {
                std::thread::sleep(Duration::from_micros(200));
            }
        }
    }
}

#[test]
fn chunks_are_there_before_they_are_needed() {
    let mut rig = Rig::new(sweep);
    rig.playing = false;
    rig.press(Press::Loop(One), 0.0);
    rig.wait_for_spares();
    record_long(&mut rig, 598);
    assert_eq!(rig.song.full(), 0);
    assert_eq!(rig.state(One), LoopState::Recording);
}

#[test]
fn memory_stops_at_ten_minutes() {
    let mut rig = Rig::new(sweep);
    rig.playing = false;
    rig.song.set.loops[0].unit = LoopUnit::Free;
    rig.song.show(&rig.store);
    rig.press(Press::Loop(One), 0.0);
    rig.wait_for_spares();
    record_long(&mut rig, 603);
    assert_eq!(rig.song.full(), 1, "{:?}", rig.song.other);
    // What was recorded stays and plays.
    assert_eq!(rig.state(One), LoopState::Playing);
    let (_, _, frames, _, _) = rig.song.done[0];
    let seconds = frames as f64 / SR;
    assert!((599.0..=601.0).contains(&seconds), "{seconds}");
    rig.song.goes_in();
    // Clearing it gives the memory back.
    rig.song.set.loops[0] = LoopSet::new(SeqId(0)).loops[0].clone();
    rig.song.show(&rig.store);
    rig.press(Press::Clear(One), rig.now());
    let t = rig.now();
    rig.to(t + 1.0);
    rig.press(Press::Loop(One), t + 1.0);
    rig.to(t + 1.1);
    rig.wait_for_spares();
    rig.to(t + 6.0);
    assert_eq!(rig.state(One), LoopState::Recording);
    assert_eq!(rig.song.full(), 1);
}

/// The song takes a loop that fills the memory, whatever the rate and
/// however it was ended.
#[test]
fn the_song_takes_the_longest_loop() {
    // Ended by the memory, and by a press just before that, whose last bar
    // no longer fits.
    for (unit, press) in [(LoopUnit::Free, None), (LoopUnit::Bars, Some(599.5))] {
        let mut rig = Rig::new(sweep);
        rig.restart_at(8_000.0);
        rig.bpm = 29.04;
        rig.song.set.loops[0].unit = unit;
        rig.song.show(&rig.store);
        rig.press(Press::Loop(One), 0.0);
        rig.wait_for_spares();
        if let Some(at) = press {
            record_long(&mut rig, 599);
            rig.to(at);
            rig.press(Press::Loop(One), at);
        }
        let more = if press.is_some() { 6 } else { 603 };
        record_long(&mut rig, more);
        assert_eq!(rig.state(One), LoopState::Playing);
        let (_, _, frames, rate, facts) = rig.song.done[0];
        let seconds = facts.frames_exact / rate;
        assert!(frames > 0 && (590.0..603.0).contains(&seconds), "{seconds}");
        rig.song.goes_in();
    }
    for rate in [
        8_000.0, 11_025.0, 16_000.0, 22_050.0, 32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0,
        176_400.0, 192_000.0, 352_800.0, 384_000.0, 705_600.0, 768_000.0,
    ] {
        let frames = longest_loop(rate);
        assert!(frames as f64 >= LOOPER_SECONDS * rate, "{rate}");
        let facts = LayerFacts {
            first: true,
            spec: LengthSpec {
                unit: Unit::Free,
                count: 0,
            },
            beats: None,
            frames_exact: frames as f64,
            bpm: 120.0,
            beats_per_bar: 4,
            offset_beats: 0.0,
            speed: 1.0,
            reversed: false,
        };
        into_a_song(frames, rate, &facts);
    }
}

#[test]
fn every_layer_has_its_own_token() {
    let mut rig = Rig::one_bar(sweep);
    // Loop 2, then a layer on Loop 1.
    rig.press(Press::Loop(Two), 4.0);
    rig.to(6.0);
    rig.press(Press::Loop(Two), 6.0);
    rig.to(8.0);
    rig.restart_at(44_100.0);
    rig.to(10.0);
    rig.press(Press::Loop(One), 10.0);
    rig.to(12.0);
    rig.press(Press::Loop(One), 12.0);
    rig.to(15.0);
    let mut other = Rig::one_bar(sweep);
    other.to(5.0);
    let mut tokens: Vec<u32> = rig.song.done.iter().map(|d| d.0).collect();
    tokens.extend(other.song.done.iter().map(|d| d.0));
    let all = tokens.len();
    tokens.sort_unstable();
    tokens.dedup();
    assert_eq!(tokens.len(), all);
    let of = |id| rig.song.done.iter().filter(move |d| d.1 == id);
    assert_eq!(of(Two).count(), 1);
    assert!(of(One).count() >= 2);
    let last = of(One).next_back().unwrap();
    assert_eq!(last.3, 44_100.0, "the rate it was captured at");
}

#[test]
fn undo_and_redo_play_what_the_song_says() {
    let mut rig = Rig::one_bar(four_tones);
    rig.input = |t| if (4.0..6.0).contains(&t) { 0.2 } else { 0.0 };
    rig.press(Press::Loop(One), 4.0);
    rig.to(6.0);
    rig.press(Press::Loop(One), 6.0);
    rig.to(8.0);
    assert_eq!(rig.song.set.loops[0].shown, 2);
    // Undo: the first layer alone; redo: both.
    rig.song.set.loops[0].shown = 1;
    rig.song.show(&rig.store);
    assert_loops(&rig.to(10.0)[4_800..], 8.1, SR, 1e-3);
    rig.song.set.loops[0].shown = 2;
    rig.song.show(&rig.store);
    let both = rig.to(12.0);
    let k = 24_000 + 9_600;
    assert!((both[k] - four_tones(0.7) - 0.2).abs() < 1e-3);
    // Clear, then undo of it: it comes back, stopped but on.
    let kept = rig.song.set.clone();
    rig.song.set.loops[0] = LoopSet::new(SeqId(0)).loops[0].clone();
    rig.song.show(&rig.store);
    rig.to(13.0);
    assert_eq!(rig.state(One), LoopState::Empty);
    rig.song.set = kept;
    rig.song.show(&rig.store);
    rig.to(14.0);
    let view = rig.store.view().loops[0];
    assert_eq!((view.state, view.on), (LoopState::Stopped, true));
    assert_eq!((view.layers, view.shown), (2, 2));
    rig.press(Press::Loop(One), 14.0);
    let back = rig.to(17.0);
    assert!((back[48_000 + k] - four_tones(0.7) - 0.2).abs() < 0.01);
}

#[test]
fn an_undo_does_not_cut_a_take() {
    let mut rig = Rig::one_bar(four_tones);
    rig.input = |t| if (4.0..8.0).contains(&t) { 0.2 } else { 0.0 };
    // Loop 2 records while Loop 1 is replaced as a whole.
    rig.press(Press::Loop(Two), 4.0);
    rig.to(5.0);
    let mut set = rig.song.set.clone();
    set.loops[0].layers.clear();
    set.loops[0].shown = 0;
    set.loops[0].on = false;
    rig.song.set = set;
    rig.song.show(&rig.store);
    rig.to(6.0);
    assert_eq!(rig.state(One), LoopState::Empty);
    assert_eq!(rig.state(Two), LoopState::Recording);
    // And Loop 2, shown empty by the song, records on too.
    rig.song.show(&rig.store);
    rig.to(8.0);
    assert_eq!(rig.state(Two), LoopState::Recording);
    rig.press(Press::Loop(Two), 8.0);
    rig.to(10.0);
    assert_eq!(
        rig.song.done.last().map(|d| (d.1, d.2)),
        Some((Two, 192_000))
    );
    assert_eq!(rig.state(Two), LoopState::Playing);
}

#[test]
fn a_song_with_loops_opens_and_plays_them() {
    let old = Rig::one_bar(four_tones);
    let mut rig = Rig::new(|_| 0.0);
    // Its files are at another rate than the loop was made at.
    let row = &old.song.set.loops[0];
    rig.song.media = old.song.media.clone();
    for pcm in rig.song.media.values_mut() {
        let had = layer_at_rate(pcm, row.frames_exact, row.rate, 1.0, 96_000.0);
        *pcm = Arc::new(had);
    }
    rig.song.set = old.song.set.clone();
    rig.song.show(&rig.store);
    rig.playing = false;
    rig.to(1.0);
    assert_eq!(rig.state(One), LoopState::Stopped);
    // The song's Play starts it.
    rig.playing = true;
    let wet = rig.to(5.0);
    assert_eq!(rig.state(One), LoopState::Playing);
    let there = wet.iter().filter(|x| x.abs() > 0.1).count();
    assert!(there > wet.len() / 3, "{there} of {}", wet.len());
    assert_eq!(rig.song.done.len(), 0);
}

#[test]
fn a_layer_without_its_file_is_silent_until_it_is_found() {
    let old = Rig::one_bar(four_tones);
    let mut rig = Rig::new(|_| 0.0);
    rig.song.set = old.song.set.clone();
    rig.song.show(&rig.store);
    rig.to(1.0);
    let view = rig.store.view().loops[0];
    assert_eq!((view.layers, view.len_beats), (1, Some(4)));
    assert_eq!(view.state, LoopState::Playing);
    assert!(rig.to(4.0).iter().all(|x| *x == 0.0));
    rig.song.media = old.song.media.clone();
    rig.song.show(&rig.store);
    rig.to(4.5);
    assert!(rig.to(6.5).iter().any(|x| x.abs() > 0.1));
}

#[test]
fn skipped_blocks_leave_the_loop_on_the_beat() {
    let mut rig = Rig::one_bar(four_tones);
    rig.to(4.7);
    // Busy blocks: the device moved, and so did the song.
    rig.skip(0.0107);
    let from = rig.now();
    let wet = rig.to(6.0);
    assert_loops(&wet[4_800..], from + 0.1, SR, 1e-3);
    // Long bypassed, and the song was located meanwhile to a place 0.3 beats
    // off the loop's beat: the loop goes on where it is, moved onto the beat.
    rig.skip(3.3);
    rig.beats += 1.3;
    let from = rig.now();
    let wet = rig.to(from + 4.0);
    let song = from + 0.65 + 0.2;
    let off = |beats: usize| {
        let at = wet[9_600..].iter().enumerate().map(|(i, w)| {
            let t = (song + beats as f64 * 0.5 + i as f64 / SR) % 2.0;
            let inside = (0.05..0.75).contains(&(t * 2.0).fract());
            if inside {
                (w - four_tones(t)).abs()
            } else {
                0.0
            }
        });
        at.fold(0.0, f32::max)
    };
    let off = [0, 1, 2, 3].map(off);
    assert!(off.iter().any(|o| *o < 0.03), "on no beat: {off:?}");
}

#[test]
fn the_view_says_when_loops_meet_and_which_are_out_of_tempo() {
    let mut rig = Rig::one_bar(sweep);
    assert_eq!(rig.store.view().meet_beats, None);
    rig.press(Press::Loop(Two), 4.0);
    rig.to(7.0);
    rig.press(Press::Loop(Two), 7.0);
    rig.to(9.0);
    let view = rig.store.view();
    assert_eq!(view.loops[1].len_beats, Some(6));
    assert_eq!(view.meet_beats, Some(12));
    assert_eq!(view.out_of_tempo, [false, false]);
    rig.bpm = 100.0;
    rig.to(9.1);
    let view = rig.store.view();
    assert_eq!(view.out_of_tempo, [true, true]);
    assert_eq!(view.meet_beats, None);
    let on = |e: &StoreEvent| matches!(e, StoreEvent::OnChanged([true, true]));
    assert!(rig.song.other.iter().any(on), "{:?}", rig.song.other);
}

#[test]
fn a_full_queue_refuses_a_press() {
    let store = LoopStore::new();
    for _ in 0..64 {
        assert!(store.press(Press::Stop, 0));
    }
    assert!(!store.press(Press::Stop, 0));
}

#[test]
fn a_press_before_the_effect_runs_is_kept() {
    let store = Arc::new(LoopStore::new());
    assert!(store.press(Press::Loop(One), 0));
    let mut rig = Rig::new(sweep);
    rig.stop();
    rig.inst = LooperInstance::new(Arc::clone(&store));
    rig.store = store;
    rig.start();
    rig.to(0.5);
    assert_eq!(rig.state(One), LoopState::Recording);
}

#[test]
fn a_second_effect_waits_for_the_engine() {
    let mut rig = Rig::one_bar(four_tones);
    let mut second = LooperInstance::new(Arc::clone(&rig.store));
    let empty = second.activate(SR, 480).unwrap();
    assert!(!second.idle().restart, "the first still has it");
    rig.to(5.0);
    rig.stop();
    assert!(second.idle().restart);
    assert!(!second.idle().restart, "asked once");
    second.deactivate(empty);
    rig.inst = second;
    rig.start();
    assert_loops(&rig.to(7.0), 5.0, SR, 1e-3);
}

#[test]
fn store_and_effect_can_go_in_any_order() {
    // The store first, while the effect runs and records.
    let mut rig = Rig::new(sweep);
    rig.press(Press::Loop(One), 0.0);
    rig.wait_for_spares();
    rig.to(0.5);
    let proc = rig.proc.take().unwrap();
    let alone = std::mem::replace(&mut rig.store, Arc::new(LoopStore::new()));
    rig.inst = LooperInstance::new(Arc::clone(&rig.store));
    assert_eq!(Arc::strong_count(&alone), 1);
    let gone = Instant::now();
    drop(alone);
    assert!(gone.elapsed() < Duration::from_secs(5), "its thread ended");
    rig.proc = Some(proc);
    rig.idles = false;
    rig.to(8.0);
    drop(rig);
    // The effect first.
    let mut rig = Rig::one_bar(sweep);
    rig.stop();
    drop(rig);
}

#[test]
fn state_says_which_unit_it_is_and_no_more() {
    let mut inst = LooperInstance::new(Arc::new(LoopStore::new()));
    let state = inst.save_state().unwrap();
    let text = String::from_utf8(state.clone()).unwrap();
    assert_eq!(text, r#"{"unit":"looper","version":1}"#);
    inst.load_state(&state).unwrap();
    assert!(inst.load_state(br#"{"unit":"delay"}"#).is_err());
    assert!(inst.info().params.is_empty());
    assert_eq!(inst.info().latency, 0);
}

/// The block sizes at which edits are tried.
const BLOCKS: [usize; 4] = [64, 480, 1_024, 2_048];

/// The loop of `one_bar(input)`, opened from its files at 48 kHz by a song
/// that plays on a device at 44.1 kHz; its layers are held back.
fn opened_at_another_rate(input: fn(f64) -> f32) -> Rig {
    let old = Rig::one_bar(input);
    let mut rig = Rig::new(|_| 0.0);
    rig.restart_at(44_100.0);
    rig.song.media = old.song.media.clone();
    rig.song.set = old.song.set.clone();
    rig.store.hold_conversion(true);
    rig.song.show(&rig.store);
    rig
}

/// The largest step from one sample to the next.
fn largest_step(wet: &[f32]) -> f32 {
    wet.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

#[test]
fn a_song_at_another_rate_opens_at_once_and_its_loop_comes_in_on_the_beat() {
    // `show` returns with the loop not ready yet.
    let mut rig = opened_at_another_rate(four_tones);
    assert_eq!(rig.store.view().loading, [true, false]);
    rig.playing = false;
    rig.to(1.0);
    let view = rig.store.view();
    assert_eq!(view.loading, [true, false]);
    let one = view.loops[0];
    assert_eq!((one.state, one.layers), (LoopState::Stopped, 1));
    assert_eq!((one.len_beats, one.frames), (Some(4), 88_200));
    // The song plays: the loop goes round, and nothing is heard.
    rig.beats = -2.0;
    rig.playing = true;
    assert!(rig.to(3.7).iter().all(|x| *x == 0.0));
    assert_eq!(rig.state(One), LoopState::Playing);
    // Ready: it comes in where it would have been, with a fade.
    rig.store.hold_conversion(false);
    let wet = rig.to(4.2);
    assert!(largest_step(&wet) < 0.05, "{}", largest_step(&wet));
    assert_eq!(rig.store.view().loading, [false; 2]);
    // The song's bar began at 1 s.
    let wet = rig.to(9.0);
    assert_loops(&wet, 4.2 - 1.0, 44_100.0, 2e-3);
}

#[test]
fn a_restart_at_another_rate_is_over_at_once_and_the_loop_keeps_its_place() {
    // On the beat, and free: 1.3 s, begun at 0.1 s.
    let mut rig = Rig::one_bar(four_tones);
    rig.to(4.7);
    rig.store.hold_conversion(true);
    rig.restart_at(44_100.0);
    assert_eq!(rig.store.view().loading, [true, false]);
    assert!(rig.to(5.6).iter().all(|x| *x == 0.0));
    assert_eq!(rig.state(One), LoopState::Playing);
    rig.store.hold_conversion(false);
    assert!(largest_step(&rig.to(5.9)) < 0.05);
    assert_loops(&rig.to(9.0), 5.9, 44_100.0, 2e-3);

    let mut rig = Rig::new(sweep);
    rig.song.set.loops[0].unit = LoopUnit::Free;
    rig.song.show(&rig.store);
    rig.to(0.1);
    rig.press(Press::Loop(One), 0.1);
    rig.wait_for_spares();
    rig.to(1.4);
    rig.press(Press::Loop(One), 1.4);
    rig.to(4.0);
    rig.store.hold_conversion(true);
    rig.restart_at(44_100.0);
    rig.to(5.0);
    rig.store.hold_conversion(false);
    rig.to(5.2);
    for (i, w) in rig.to(8.0).iter().enumerate() {
        let part = (5.2 + i as f64 / 44_100.0 - 0.1) % 1.3;
        if (0.05..1.25).contains(&part) {
            let want = sweep(0.1 + part);
            assert!((w - want).abs() < 5e-3, "at {part}: {w}, not {want}");
        }
    }
}

#[test]
fn the_buttons_of_a_loop_that_is_not_ready_do_nothing() {
    let mut rig = Rig::one_bar(four_tones);
    rig.store.hold_conversion(true);
    rig.restart_at(44_100.0);
    rig.to(4.5);
    // Neither an overdub nor a Clear.
    rig.press(Press::Loop(One), 4.5);
    rig.to(5.0);
    assert_eq!(rig.state(One), LoopState::Playing);
    rig.press(Press::Clear(One), 5.0);
    rig.to(5.1);
    assert_eq!(rig.store.view().loops[0].layers, 1);
    // Stop is not its own button: it stays stopped when it is ready.
    rig.press(Press::Stop, 5.1);
    rig.to(5.5);
    assert_eq!(rig.state(One), LoopState::Stopped);
    rig.press(Press::Loop(One), 5.5);
    rig.to(5.6);
    assert_eq!(rig.state(One), LoopState::Stopped);
    rig.store.hold_conversion(false);
    rig.to(6.0);
    let view = rig.store.view();
    assert_eq!(view.loading, [false; 2]);
    assert_eq!(view.loops[0].state, LoopState::Stopped);
    // The song had it on when it was loaded; the Stop was later.
    assert!(!view.loops[0].on);
    // Now they work.
    rig.press(Press::Loop(One), 6.0);
    rig.to(6.5);
    assert_eq!(rig.state(One), LoopState::Playing);
    assert_eq!(rig.song.done.len(), 1);
}

#[test]
fn a_recording_on_the_other_loop_goes_on_while_one_is_made_ready() {
    // Loop 1 is long, so that its conversion takes a while, and the main
    // thread does not come.
    let mut rig = Rig::new(sweep);
    rig.song.set.loops[0].unit = LoopUnit::Free;
    rig.song.set.loops[1].unit = LoopUnit::Free;
    rig.song.show(&rig.store);
    rig.wait_and_press();
    rig.to(20.0);
    rig.press(Press::Loop(One), 20.0);
    rig.to(21.0);
    rig.store.hold_conversion(true);
    rig.restart_at(44_100.0);
    rig.to(22.0);
    rig.press(Press::Loop(Two), 22.0);
    rig.wait_for_spares();
    rig.to(23.0);
    assert_eq!(rig.store.view().loading, [true, false]);
    rig.idles = false;
    rig.store.hold_conversion(false);
    // Longer than the spare chunks last. As fast as real time at most, or the thread could not keep up.
    let began = Instant::now();
    while rig.now() < 27.0 {
        rig.to(rig.now() + 0.05);
        let ahead = rig.now() - 23.0 - began.elapsed().as_secs_f64();
        if ahead > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(ahead));
        }
    }
    rig.idles = true;
    rig.press(Press::Loop(Two), 27.0);
    rig.to(29.0);
    assert_eq!(rig.store.view().loading, [false; 2]);
    assert_eq!(rig.song.full(), 0);
    let (_, id, frames, rate, _) = rig.song.done[1];
    assert_eq!((id, frames, rate), (Two, 5 * 44_100, 44_100.0));
    let left = &rig.song.media[&rig.song.set.loops[1].layers[0].media].left;
    // Its last 0.1 s is blended into its start.
    for (i, x) in left.iter().enumerate().take(215_000).skip(1_000) {
        let want = sweep(22.0 + i as f64 / 44_100.0);
        assert!((x - want).abs() < 1e-3, "frame {i}");
    }
}

#[test]
fn an_edit_while_a_loop_is_made_ready_wins() {
    let mut rig = opened_at_another_rate(four_tones);
    rig.to(0.5);
    // Another song's loop in its place, in the middle of the work.
    let other = Rig::one_bar(|t| if t < 2.0 { 0.2 } else { 0.0 });
    let media = MediaId(1 << 41);
    let row = &other.song.set.loops[0];
    let pcm = Arc::clone(&other.song.media[&row.layers[0].media]);
    rig.song.media.insert(media, pcm);
    rig.song.set.loops[0].layers[0].media = media;
    rig.store.hold_conversion(false);
    std::thread::sleep(Duration::from_millis(5));
    rig.song.show(&rig.store);
    rig.to(4.0);
    assert_eq!(rig.store.view().loading, [false; 2]);
    let wet = rig.to(6.0);
    assert!((wet[44_100] - 0.2).abs() < 1e-3, "{}", wet[44_100]);
    // Cleared while it is made ready: it is empty, and records.
    let mut rig = opened_at_another_rate(four_tones);
    rig.to(0.5);
    rig.clear();
    rig.to(0.6);
    assert_eq!(rig.store.view().loading, [false; 2]);
    assert_eq!(rig.state(One), LoopState::Empty);
    rig.press(Press::Loop(One), 1.0);
    rig.to(1.5);
    assert_eq!(rig.state(One), LoopState::Recording);
}

#[test]
fn an_edit_of_a_loop_that_plays_leaves_no_hole() {
    // Its second layer has to come from its file, at another rate.
    let mut rig = Rig::new(levels);
    rig.wait_and_press();
    rig.to(2.0);
    rig.press(Press::Loop(One), 2.0);
    rig.to(7.0);
    let before = rig.song.set.loops[0].clone();
    let pcm = &rig.song.media[&before.layers[0].media];
    let second = layer_at_rate(pcm, before.frames_exact, before.rate, 1.0, 44_100.0);
    let media = MediaId(1 << 41);
    rig.song.media.insert(media, Arc::new(second));
    let row = &mut rig.song.set.loops[0];
    row.layers.push_back(LoopLayer {
        media,
        speed: 1.0,
        reversed: false,
    });
    row.shown = 2;
    rig.store.hold_conversion(true);
    rig.song.show(&rig.store);
    rig.to(8.1);
    // Within a round: the loop's ends are blended.
    let wet = rig.to(9.8);
    assert!(wet.iter().all(|x| (x - 0.01).abs() < 1e-3), "it sounds on");
    assert_eq!(rig.store.view().loading, [true, false]);
    rig.store.hold_conversion(false);
    rig.assert_as_the_song(0.02, "with its second layer");
    assert_eq!(rig.store.view().loading, [false; 2]);
}

#[test]
fn a_store_can_go_while_it_makes_a_loop_ready() {
    let mut old = Rig::new(sweep);
    old.song.set.loops[0].unit = LoopUnit::Free;
    old.song.show(&old.store);
    old.wait_and_press();
    old.to(60.0);
    old.press(Press::Loop(One), 60.0);
    old.to(62.0);
    let mut rig = Rig::new(|_| 0.0);
    rig.restart_at(44_100.0);
    rig.song.media = old.song.media.clone();
    rig.song.set = old.song.set.clone();
    rig.song.show(&rig.store);
    assert_eq!(rig.store.view().loading, [true, false]);
    std::thread::sleep(Duration::from_millis(20));
    let began = Instant::now();
    drop(rig);
    // Without optimisation all of it takes about 5 s.
    assert!(began.elapsed() < Duration::from_secs(2));
}

/// Another level in each bar, so that the sum tells which layers sound.
fn levels(t: f64) -> f32 {
    match (t / 2.0) as u32 {
        0 => 0.01,
        2 => 0.02,
        4 => 0.04,
        6 => 0.08,
        _ => 0.0,
    }
}

/// Three layers of 0.01, 0.02 and 0.04, the last undone; then an overdub of
/// 0.08, which ended 0.1 s ago.
fn just_overdubbed(block: usize) -> Rig {
    let mut rig = Rig::new(levels);
    rig.block = block;
    rig.wait_and_press();
    rig.to(2.0);
    rig.press(Press::Loop(One), 2.0);
    rig.take(4.0, 6.0);
    rig.take(8.0, 10.0);
    rig.to(11.0);
    assert_eq!(rig.song.set.loops[0].layers.len(), 3);
    rig.shown(2);
    rig.take(12.0, 14.0);
    rig.to(14.1);
    assert_eq!(rig.song.set.loops[0].layers.len(), 3, "too early to land");
    rig
}

#[test]
fn an_undo_while_a_layer_settles_reaches_the_engine() {
    for block in BLOCKS {
        let mut rig = just_overdubbed(block);
        rig.shown(1);
        rig.assert_as_the_song(0.09, &format!("blocks of {block}"));
    }
}

#[test]
fn a_redo_while_a_layer_settles_reaches_the_engine() {
    for block in BLOCKS {
        let mut rig = just_overdubbed(block);
        rig.shown(3);
        rig.assert_as_the_song(0.15, &format!("blocks of {block}"));
    }
}

/// A loop of 0.01, cleared; then a take of 0.04 from 8 s on, in which the
/// Clear is undone.
fn undone_in_a_take(block: usize, count: u16) -> Rig {
    let mut rig = Rig::new(levels);
    rig.block = block;
    rig.wait_and_press();
    rig.to(2.0);
    rig.press(Press::Loop(One), 2.0);
    rig.to(5.0);
    let kept = rig.song.set.clone();
    rig.clear();
    rig.song.set.loops[0].count = count;
    rig.song.show(&rig.store);
    rig.to(8.0);
    rig.press(Press::Loop(One), 8.0);
    rig.to(9.0);
    assert_eq!(rig.state(One), LoopState::Recording);
    rig.song.set = kept;
    rig.song.show(&rig.store);
    rig
}

#[test]
fn a_take_that_ends_by_itself_is_not_lost_to_an_undo() {
    for block in BLOCKS {
        for (replaces, level) in [(true, 0.04), (false, 0.05)] {
            let mut rig = undone_in_a_take(block, 4);
            rig.song.replaces = replaces;
            rig.assert_as_the_song(level, &format!("blocks of {block}"));
            assert_eq!(rig.song.done.len(), 2);
        }
    }
}

#[test]
fn a_take_that_a_gap_ends_is_not_lost_to_an_undo() {
    for block in BLOCKS {
        for (replaces, level) in [(true, 0.04), (false, 0.05)] {
            let mut rig = undone_in_a_take(block, 0);
            rig.song.replaces = replaces;
            rig.to(9.9);
            rig.skip(1.2);
            rig.assert_as_the_song(level, &format!("blocks of {block}"));
            assert_eq!(rig.song.done.len(), 2);
        }
    }
}

#[test]
fn a_dropped_overdub_does_not_take_undone_layers_from_the_song() {
    // The engine let the undone layer go when the overdub's first round was
    // whole; then the press comes in that drops that round.
    let mut rig = Rig::new(levels);
    rig.wait_and_press();
    rig.to(2.0);
    rig.press(Press::Loop(One), 2.0);
    rig.take(4.0, 6.0);
    rig.to(7.0);
    rig.shown(1);
    rig.to(8.0);
    rig.press(Press::Loop(One), 8.0);
    rig.to(10.1);
    rig.press(Press::Stop, 9.98);
    rig.to(11.0);
    assert_eq!(rig.song.done.len(), 2, "the overdub is gone");
    rig.press(Press::Loop(One), 12.0);
    rig.to(13.0);
    rig.shown(2);
    rig.assert_as_the_song(0.03, "redone");
}

#[test]
fn a_device_that_counts_from_0_again_changes_nothing() {
    // While it plays: an edit is taken at once.
    let mut rig = Rig::new(levels);
    rig.wait_and_press();
    rig.to(2.0);
    rig.press(Press::Loop(One), 2.0);
    rig.take(4.0, 6.0);
    rig.to(6.9);
    rig.restart();
    rig.to(7.0);
    rig.shown(1);
    rig.to(7.1);
    assert_eq!(rig.store.view().loops[0].shown, 1);
    rig.assert_as_the_song(0.01, "played over it");
    rig.restart();
    rig.song.set.loops[0] = LoopRow::default();
    rig.song.show(&rig.store);
    rig.to(rig.now() + 0.1);
    assert_eq!(rig.store.view().loops[0].layers, 0);

    // While it records: what follows is not held up.
    let mut rig = Rig::new(four_tones);
    rig.wait_and_press();
    rig.to(1.2);
    rig.restart();
    rig.to(3.0);
    assert_eq!(rig.song.done.len(), 1);
    rig.clear();
    rig.to(3.1);
    assert_eq!(rig.store.view().loops[0].layers, 0);
}

#[test]
fn a_loop_the_engine_cannot_play_is_not_taken_for_the_songs() {
    let old = Rig::one_bar(four_tones);
    let mut rig = Rig::new(|_| 0.0);
    rig.song.media = old.song.media.clone();
    rig.song.set = old.song.set.clone();
    rig.song.set.loops[0].frames_exact = 10.0;
    rig.song.show(&rig.store);
    rig.to(1.0);
    assert_eq!(rig.state(One), LoopState::Empty);
    // The same layers, now with their length.
    rig.song.set = old.song.set.clone();
    rig.song.show(&rig.store);
    rig.to(2.0);
    assert_eq!(rig.store.view().loops[0].frames, 96_000);
    // All of its sound is there, not what was cut to the wrong length.
    rig.press(Press::Loop(One), 2.0);
    rig.to(3.0);
    assert_loops(&rig.to(8.0), 3.0, SR, 1e-3);
}

#[test]
fn a_loop_whose_length_is_corrected_has_all_its_sound() {
    // Half its length is one that can be played; at the files' rate and at
    // another.
    for rate in [SR, 44_100.0] {
        let old = Rig::one_bar(four_tones);
        let mut rig = Rig::new(|_| 0.0);
        rig.restart_at(rate);
        rig.playing = false;
        rig.song.media = old.song.media.clone();
        rig.song.set = old.song.set.clone();
        let row = &mut rig.song.set.loops[0];
        (row.frames_exact, row.beats) = (48_000.0, Some(2));
        rig.song.show(&rig.store);
        rig.to(1.0);
        assert_eq!(rig.store.view().loops[0].frames, rate as u64);
        rig.song.set = old.song.set.clone();
        rig.song.show(&rig.store);
        rig.to(2.0);
        let view = rig.store.view().loops[0];
        assert_eq!((view.frames, view.len_beats), (2 * rate as u64, Some(4)));
        rig.press(Press::Loop(One), 2.0);
        rig.to(3.0);
        assert_loops(&rig.to(8.0), 3.0, rate, 5e-3);
    }
}

#[test]
fn a_loop_that_the_song_emptied_does_not_record_after_a_restart() {
    // The recording is undone while no effect runs, or before its first
    // block.
    for before in [true, false] {
        let mut rig = Rig::one_bar(sweep);
        rig.to(5.0);
        rig.store.hold_conversion(true);
        let undo = |rig: &mut Rig| {
            rig.song.set.loops[0] = LoopRow::default();
            rig.song.show(&rig.store);
        };
        rig.stop();
        if before {
            undo(&mut rig);
        }
        rig.since = rig.now();
        rig.run = 0;
        rig.rate = 44_100.0;
        rig.start();
        if !before {
            undo(&mut rig);
        }
        rig.to(5.5);
        assert_eq!(rig.state(One), LoopState::Empty, "{before}");
        rig.to(8.0);
        assert_eq!(rig.song.done.len(), 1);
    }
}

/// The device's rate before a restart is [`SR`]; these come after it.
const RATES: [f64; 2] = [SR, 44_100.0];

#[test]
fn no_press_made_before_a_restart_starts_a_take() {
    for rate in RATES {
        // Two to come when the device goes, which comes back when the first
        // is long over, and the second not.
        for away in [0.0, 2.15, 2.7] {
            let mut rig = Rig::new(sweep);
            rig.to(3.0);
            rig.press(Press::Loop(One), 3.2);
            rig.press(Press::Loop(One), 4.9);
            rig.to(3.1);
            rig.stop();
            rig.come_back(away, rate);
            rig.to(rig.now() + 4.0);
            assert_eq!(rig.state(One), LoopState::Empty, "{away}, {rate}");
            assert!(rig.song.done.is_empty());
            // One made after it works.
            rig.press(Press::Loop(One), rig.now());
            rig.to(rig.now() + 1.0);
            assert_eq!(rig.state(One), LoopState::Recording);
        }
        // One a minute old.
        let mut rig = Rig::new(sweep);
        rig.to(3.0);
        rig.stop();
        rig.press(Press::Loop(One), 3.0);
        rig.come_back(60.0, rate);
        rig.to(rig.now() + 1.0);
        assert_eq!(rig.state(One), LoopState::Empty, "{rate}");
        // A take waits for its beat, and is given up while the device is
        // away; or it is not.
        for pressed in [true, false] {
            let mut rig = Rig::new(sweep);
            rig.to(2.8);
            rig.press(Press::Loop(One), 2.8);
            rig.to(2.85);
            assert_eq!(rig.state(One), LoopState::Waiting);
            rig.stop();
            if pressed {
                rig.press(Press::Loop(One), 2.9);
            }
            rig.come_back(0.05, rate);
            rig.to(5.0);
            assert_eq!(rig.state(One), LoopState::Empty, "{pressed}, {rate}");
        }
        // The effect was removed, and that is undone.
        let mut rig = Rig::new(sweep);
        rig.to(3.0);
        rig.press(Press::Loop(One), 3.2);
        rig.to(3.1);
        rig.stop();
        assert!(rig.store.finish());
        rig.come_back(0.0, rate);
        rig.to(4.0);
        assert_eq!(rig.state(One), LoopState::Empty, "{rate}");
        assert!(rig.song.done.is_empty());
    }
}

#[test]
fn no_press_made_before_a_restart_starts_an_overdub() {
    for rate in RATES {
        // Its start is made while the loop is not ready, its end when it is.
        let mut rig = Rig::one_bar(sweep);
        rig.press(Press::Loop(One), 4.3);
        rig.press(Press::Loop(One), 4.8);
        rig.to(4.1);
        rig.store.hold_conversion(true);
        rig.restart_at(rate);
        rig.to(4.5);
        rig.store.hold_conversion(false);
        rig.to(8.0);
        assert_eq!(rig.state(One), LoopState::Playing, "{rate}");
        assert_eq!(rig.song.done.len(), 1);
        // The end of a take that the restart ended.
        let mut rig = Rig::new(sweep);
        rig.song.set.loops[0].unit = LoopUnit::Free;
        rig.song.show(&rig.store);
        rig.wait_and_press();
        rig.to(2.0);
        rig.press(Press::Loop(One), 2.2);
        rig.to(2.1);
        rig.restart_at(rate);
        rig.to(5.0);
        assert_eq!(rig.state(One), LoopState::Playing, "{rate}");
        assert_eq!(rig.song.done.len(), 1);
        assert_eq!(rig.song.done[0].2, 100_800);
    }
}

#[test]
fn a_stop_and_a_clear_made_before_a_restart_are_carried_out() {
    for rate in RATES {
        for to_come in [true, false] {
            // Whether the engine has them, or they still wait for it.
            let press = |rig: &mut Rig, presses: &[Press]| {
                let at = if to_come { 4.5 } else { 4.0 };
                if !to_come {
                    rig.stop();
                }
                for p in presses {
                    rig.press(*p, at);
                }
                if to_come {
                    rig.to(4.1);
                    rig.stop();
                }
                rig.come_back(0.1, rate);
                // At once: not at their time.
                rig.to(4.3);
            };
            let what = format!("{to_come}, {rate}");
            let mut rig = Rig::one_bar(sweep);
            press(&mut rig, &[Press::Stop]);
            assert_eq!(rig.state(One), LoopState::Stopped, "{what}");
            let mut rig = Rig::one_bar(sweep);
            rig.song.set.loops[0] = LoopRow::default();
            press(&mut rig, &[Press::Clear(One), Press::Loop(One)]);
            rig.song.show(&rig.store);
            rig.to(7.0);
            assert_eq!(rig.state(One), LoopState::Empty, "{what}");
            assert_eq!(rig.song.done.len(), 1);
        }
    }
}

#[test]
fn no_press_made_before_the_end_of_a_long_bypass_starts_anything() {
    // The button is pressed while no block comes; or before, for a time
    // that comes meanwhile or after.
    for at in [3.5, 3.05, 4.4] {
        let mut rig = Rig::new(sweep);
        rig.to(3.0);
        if at != 3.5 {
            rig.press(Press::Loop(One), at);
            rig.to(3.02);
        }
        rig.skip(0.5);
        if at == 3.5 {
            rig.press(Press::Loop(One), at);
        }
        rig.skip(0.6);
        rig.to(6.0);
        assert_eq!(rig.state(One), LoopState::Empty, "{at}");
        assert!(rig.song.done.is_empty());
        // One made after it works.
        rig.press(Press::Loop(One), 6.0);
        rig.to(6.5);
        assert_eq!(rig.state(One), LoopState::Recording, "{at}");
    }
    // A take that waits for its beat is given up.
    let mut rig = Rig::new(sweep);
    rig.to(2.8);
    rig.press(Press::Loop(One), 2.8);
    rig.to(2.85);
    assert_eq!(rig.state(One), LoopState::Waiting);
    rig.skip(1.1);
    rig.to(5.0);
    assert_eq!(rig.state(One), LoopState::Empty);
    // One that records ends at the bypass, and a press for its end begins no
    // overdub.
    let mut rig = Rig::new(sweep);
    rig.wait_and_press();
    rig.to(2.0);
    rig.skip(0.5);
    rig.press(Press::Loop(One), rig.now());
    rig.skip(0.6);
    rig.to(6.0);
    assert_eq!(rig.state(One), LoopState::Playing);
    assert_eq!(rig.song.done.len(), 1);
    assert_eq!(rig.song.done[0].2, 96_000);
}

#[test]
fn a_stop_and_a_clear_made_in_a_long_bypass_are_carried_out() {
    let bypassed = |presses: &[Press], cleared: bool| {
        let mut rig = Rig::one_bar(sweep);
        rig.skip(0.6);
        for p in presses {
            // For a time still to come: they count at once.
            rig.press(*p, rig.now() + 1.5);
        }
        if cleared {
            rig.song.set.loops[0] = LoopRow::default();
        }
        rig.skip(0.6);
        rig.to(rig.now() + 0.1);
        rig.song.show(&rig.store);
        let state = rig.state(One);
        rig.to(rig.now() + 3.0);
        assert_eq!(rig.state(One), state);
        state
    };
    assert_eq!(bypassed(&[Press::Stop], false), LoopState::Stopped);
    let clear = [Press::Clear(One), Press::Loop(One)];
    assert_eq!(bypassed(&clear, true), LoopState::Empty);
}

#[test]
fn a_press_made_in_a_short_gap_keeps_its_time() {
    let mut rig = Rig::new(sweep);
    rig.song.set.loops[0].unit = LoopUnit::Free;
    rig.song.show(&rig.store);
    rig.to(3.0);
    rig.skip(0.8);
    rig.press(Press::Loop(One), 3.7);
    rig.skip(0.1);
    rig.to(5.0);
    assert_eq!(rig.state(One), LoopState::Recording);
    rig.press(Press::Loop(One), 5.0);
    rig.to(6.0);
    assert_eq!(rig.song.done[0].2, 62_400);
}

#[test]
fn a_song_stopped_during_a_restart_keeps_the_loops_place() {
    for rate in RATES {
        for stopped_before in [false, true] {
            // Loop 1 begins on the song's second beat, Loop 2 on its fourth.
            let mut rig = Rig::new(sweep);
            for (id, from) in [(One, 0.5), (Two, 3.5)] {
                rig.to(from);
                rig.press(Press::Loop(id), from);
                rig.to(from + 2.0);
                rig.press(Press::Loop(id), from + 2.0);
            }
            rig.to(8.0);
            if stopped_before {
                rig.song.set.with_song = false;
                rig.song.show(&rig.store);
                rig.to(8.1);
                rig.play(false);
                rig.to(8.2);
            }
            let before = rig.store.view().loops.map(|l| l.offset_beats);
            rig.stop();
            if !stopped_before {
                rig.play(false);
            }
            rig.come_back(0.0, rate);
            rig.to(rig.now() + 0.5);
            let after = rig.store.view().loops.map(|l| l.offset_beats);
            assert_eq!(after, before, "{stopped_before}, {rate}");
            // And at the next Play it is on its beat of the bar.
            rig.song.set.with_song = true;
            rig.song.show(&rig.store);
            rig.to(rig.now() + 0.2);
            rig.beats = rig.beats.floor() - rig.beats.rem_euclid(4.0).floor();
            rig.play(true);
            rig.to(rig.now() + 1.0);
            let at = rig.beats + rig.now() * 2.0;
            for (l, distance) in rig.store.view().loops.iter().zip(before) {
                let place = (at - distance).rem_euclid(4.0) / 4.0;
                let off = (f64::from(l.position) - place + 0.5).rem_euclid(1.0) - 0.5;
                assert!(off.abs() < 0.001, "{stopped_before}, {rate}: {off}");
            }
        }
    }
}

#[test]
fn restarts_and_long_bypasses_at_random_start_nothing_and_lose_nothing() {
    for seed in 1..=12u64 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        // From 0 to 1.
        let mut random = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut rig = Rig::new(sweep);
        rig.song.parts = true;
        rig.song.set.loops[1].unit = LoopUnit::Free;
        rig.song.show(&rig.store);
        // Presses at random; true if that clears Loop 1.
        let press = |rig: &mut Rig, x: f64, ahead: f64| {
            let p = match (x * 10.0) as u32 {
                0..=3 => Press::Loop(One),
                4..=6 => Press::Loop(Two),
                7 | 8 => Press::Stop,
                _ => Press::Clear(One),
            };
            if p != Press::Clear(One) {
                rig.press(p, rig.now() + ahead);
            } else {
                // The song is cleared now, so the loop is too.
                rig.press(p, rig.now());
                rig.song.set.loops[0].layers.clear();
                rig.song.set.loops[0].shown = 0;
                rig.song.show(&rig.store);
            }
            p == Press::Clear(One)
        };
        // How many layers of each loop must have come in the end.
        let mut owed = [0; 2];
        // Since when each loop records, and whether one may.
        let mut since = [None::<f64>; 2];
        let mut may = true;
        let look = |rig: &mut Rig, to: f64, since: &mut [Option<f64>; 2], may: bool| {
            while rig.now() + 1e-3 < to {
                rig.to((rig.now() + 0.05).min(to));
                for (id, since) in [One, Two].into_iter().zip(since.iter_mut()) {
                    let records = rig.is_recording(id);
                    assert!(may || !records, "{seed}: {id:?} at {}", rig.now());
                    let sounds = records && rig.state(id) != LoopState::Waiting;
                    *since = sounds.then(|| since.unwrap_or(rig.now()));
                }
            }
        };
        for _ in 0..14 {
            for _ in 0..(random() * 3.0) as u32 {
                let ahead = if random() < 0.5 { 0.0 } else { random() * 5.0 };
                if press(&mut rig, random(), ahead) {
                    owed[0] = 0;
                }
                may = true;
            }
            let to = rig.now() + 0.05 + random() * 1.5;
            look(&mut rig, to, &mut since, may);
            if random() < 0.5 {
                continue;
            }
            let count = |rig: &Rig, id| rig.song.done.iter().filter(|d| d.1 == id).count();
            for ((id, owed), at) in [One, Two].into_iter().zip(&mut owed).zip(since) {
                if at.is_some_and(|at| rig.now() - at > 0.3) {
                    *owed = count(&rig, id).max(*owed) + 1;
                }
            }
            // A restart, or a long bypass.
            let bypass = random() < 0.3;
            if bypass {
                rig.skip(0.6 + random() * 2.0);
            } else {
                rig.stop();
            }
            if random() < 0.5 && press(&mut rig, random(), random() * 5.0 - 1.0) && bypass {
                owed[0] = 0;
            }
            if bypass {
                rig.skip(0.5);
            } else {
                let away = if random() < 0.5 { 0.0 } else { random() * 3.0 };
                let rate = RATES[usize::from(random() < 0.5)];
                rig.come_back(away, rate);
            }
            since = [None; 2];
            may = false;
            let to = rig.now() + 0.05 + random() * 2.0;
            look(&mut rig, to, &mut since, may);
            // After a bypass a take comes once its first round has settled.
            for (id, owed) in [One, Two].into_iter().zip(owed) {
                let has = count(&rig, id);
                assert!(bypass || has >= owed, "{seed}: a take of {id:?} is lost");
            }
        }
        // Presses still to come may begin something: stop that too.
        for _ in 0..2 {
            rig.press(Press::Stop, rig.now());
            rig.to(rig.now() + 3.0);
        }
        for (id, owed) in [One, Two].into_iter().zip(owed) {
            let has = rig.song.done.iter().filter(|d| d.1 == id).count();
            assert!(has >= owed, "{seed}: a take of {id:?} is lost");
        }
        let view = rig.store.view();
        assert_eq!(view.loading, [false; 2], "{seed}");
        for (row, l) in rig.song.set.loops.iter().zip(view.loops) {
            let has = (usize::from(l.layers), l.shown);
            assert_eq!(has, (row.layers.len(), row.shown), "{seed}");
        }
    }
}

#[test]
fn a_cleared_loop_lets_go_of_its_audio() {
    let mut rig = opened_at_another_rate(four_tones);
    rig.to(0.5);
    assert!(rig.store.sound_chunks() > 0);
    rig.clear();
    rig.to(0.6);
    assert_eq!(rig.store.view().loops[0].layers, 0);
    assert_eq!(rig.store.sound_chunks(), 0);
    // In the middle of the work.
    let mut rig = opened_at_another_rate(four_tones);
    rig.to(0.5);
    rig.store.hold_conversion(false);
    std::thread::sleep(Duration::from_millis(5));
    assert!(rig.store.is_converting());
    rig.clear();
    rig.to(0.6);
    wait_for(|| !rig.store.is_converting() && rig.store.sound_chunks() == 0);
}

#[test]
fn an_edit_made_before_the_engine_said_no_still_counts() {
    let old = Rig::one_bar(four_tones);
    let mut rig = Rig::new(|_| 0.0);
    rig.song.media = old.song.media.clone();
    rig.song.set = old.song.set.clone();
    rig.song.set.loops[0].frames_exact = 10.0;
    rig.song.show(&rig.store);
    // No block came yet: the bad loop is still on its way.
    rig.song.set = old.song.set.clone();
    rig.song.show(&rig.store);
    rig.to(1.0);
    assert_eq!(rig.store.view().loops[0].frames, 96_000);
}

#[test]
fn a_take_of_one_block_after_a_restart_is_kept() {
    let mut rig = Rig::new(sweep);
    rig.block = 2_048;
    rig.stop();
    rig.start();
    rig.song.set.loops[0].unit = LoopUnit::Free;
    rig.song.show(&rig.store);
    rig.to(1.0);
    rig.restart_at(44_100.0);
    let block = 2_048.0 / 44_100.0;
    rig.to(rig.now() + block);
    rig.press(Press::Loop(One), rig.now());
    rig.to(rig.now() + block);
    rig.restart();
    rig.restart_at(SR);
    rig.to(rig.now() + 1.0);
    assert_eq!(rig.song.done.len(), 1);
}

#[test]
fn a_clear_while_a_layer_settles_leaves_engine_and_song_the_same() {
    for block in BLOCKS {
        let mut rig = just_overdubbed(block);
        rig.clear();
        // The layer was whole before the Clear, so it is not lost: the song
        // gets it, and the engine plays what the song has.
        rig.to(20.0);
        let row = rig.song.set.loops[0].clone();
        let view = rig.store.view().loops[0];
        let has = (usize::from(view.layers), view.shown);
        assert_eq!(has, (row.layers.len(), row.shown), "blocks of {block}");
        assert_eq!(rig.song.done.len(), 4);
    }
}

#[test]
fn back_at_its_own_rate_a_loop_is_as_it_was_recorded() {
    let mut rig = Rig::one_bar(sweep);
    let before = rig.to(6.0);
    for rate in [44_100.0, 96_000.0, SR] {
        rig.restart_at(rate);
        rig.to(rig.now() + 2.0);
    }
    let end = (rig.now() / 2.0).ceil() * 2.0 + 2.0;
    rig.to(end);
    let after = rig.to(end + 2.0);
    let same = |k: usize| before.iter().any(|b| *b == after[k]);
    let far = |by: usize| {
        let pairs = before[10_000..90_000].iter().zip(&after[10_000 + by..]);
        pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    };
    // The place may be a frame off; the samples may not.
    assert!(same(20_000) && (0..3).any(|by| far(by) < 1e-6));
}

#[test]
fn a_slow_main_thread_and_a_full_queue_lose_nothing() {
    // The queue back holds 4, and the main thread does not come for bars.
    let mut rig = Rig::with(levels, LoopStore::with_return_queue(4));
    rig.idles = false;
    rig.wait_and_press();
    rig.to(2.0);
    rig.press(Press::Loop(One), 2.0);
    rig.take(4.0, 6.0);
    rig.take(8.0, 10.0);
    rig.to(11.0);
    rig.press(Press::Loop(Two), 12.0);
    rig.to(14.0);
    rig.press(Press::Loop(Two), 14.0);
    rig.to(16.0);
    assert!(rig.song.done.is_empty());
    rig.idles = true;
    rig.assert_as_the_song(0.07 + 0.08, "late");
    let of = |id| rig.song.done.iter().filter(move |d| d.1 == id).count();
    assert_eq!((of(One), of(Two)), (3, 1));
    // An edit, a Clear and another take, all before the next idle.
    rig.idles = false;
    rig.shown(1);
    rig.clear();
    let t = (rig.now() / 2.0).ceil() * 2.0;
    rig.to(t);
    rig.press(Press::Loop(One), t);
    rig.to(t + 2.0);
    rig.press(Press::Loop(One), t + 2.0);
    rig.to(t + 3.0);
    rig.idles = true;
    rig.to(t + 5.0);
    let row = &rig.song.set.loops[0];
    assert_eq!((row.layers.len(), row.shown), (1, 1));
    let view = rig.store.view().loops[0];
    assert_eq!((view.layers, view.shown), (1, 1));
}

/// What Loop 1 recorded, pressed at 1 s and at 2.5 s, for a device and a
/// graph as `set` says: its frames and its sound.
fn recorded_with(source: LoopSource, set: impl Fn(&mut BlockInfo) + 'static) -> (u64, Vec<f32>) {
    let mut rig = Rig::new(sweep);
    rig.song.set.loops[0].unit = LoopUnit::Free;
    rig.song.show(&rig.store);
    rig.delays = Box::new(set);
    rig.to(1.05);
    let press = |rig: &Rig, t| assert!(rig.store.press_for(Press::Loop(One), rig.ns(t), source));
    press(&rig, 1.0);
    rig.to(2.55);
    press(&rig, 2.5);
    rig.to(7.0);
    let (_, _, frames, _, _) = rig.song.done[0];
    let media = rig.song.set.loops[0].layers[0].media;
    (frames, rig.song.media[&media].left.clone())
}

/// Whether `left` is the input from `late` frames after 1 s on.
#[track_caller]
fn begins(left: &[f32], late: i64, what: &str) {
    for k in [6_000, 30_000, 60_000] {
        let want = sweep(1.0 + (k as i64 + late) as f64 / SR);
        assert!((left[k] - want).abs() < 1e-3, "{what}: {k}");
    }
}

#[test]
fn the_delay_of_the_input_moves_the_sound_and_not_the_press() {
    for (delay, latency) in [(0, 0), (480, 0), (0, 1_024), (700, 2_048), (-100, 300)] {
        let (frames, left) = recorded_with(LoopSource::LiveAudio, move |i| {
            (i.input_delay, i.graph_latency) = (delay, latency);
        });
        let what = format!("{delay}, {latency}");
        assert_eq!(frames, 72_000, "{what}: the presses");
        // What was heard at the press had come by here `latency` before, and
        // what was sung to it comes `latency` after that, and the delay.
        begins(&left, delay, &what);
    }
}

#[test]
fn what_is_live_is_read_as_late_as_it_comes() {
    // The graph's latency, the looper's arrival, the lead of the live strip.
    for (latency, arrival, lead) in [(512, 0, 0), (512, 512, 512), (900, 500, 200)] {
        let facts = move |i: &mut BlockInfo| {
            (i.input_delay, i.output_delay) = (700, 300);
            (i.graph_latency, i.arrival, i.live_lead) = (latency, arrival, lead);
        };
        let (arrival, lead) = (arrival as i64, lead as i64);
        for (source, late) in [
            (LoopSource::LiveAudio, arrival + 700 - lead),
            (LoopSource::LiveInstrument, arrival + 300),
            (LoopSource::Playback, arrival - latency as i64),
        ] {
            let (frames, left) = recorded_with(source, facts);
            let what = format!("{source:?}, {latency} {arrival} {lead}");
            assert_eq!(frames, 72_000, "{what}");
            begins(&left, late, &what);
        }
    }
}

#[test]
fn a_press_without_a_time_is_made_with_what_is_heard_now() {
    // The graph's latency, and the looper's arrival.
    for (latency, arrival) in [(0, 0), (1_024, 0), (1_024, 1_024), (900, 500)] {
        let sound = |timed: bool| {
            let mut rig = Rig::new(sweep);
            rig.song.set.loops[0].unit = LoopUnit::Free;
            rig.song.show(&rig.store);
            rig.delays = Box::new(move |i| (i.graph_latency, i.arrival) = (latency, arrival));
            for t in [1.0, 2.5] {
                rig.to(t);
                // The next block is heard from now on.
                let at = if timed { rig.ns(t) } else { 0 };
                assert!(rig.store.press(Press::Loop(One), at));
            }
            rig.to(7.0);
            let media = rig.song.set.loops[0].layers[0].media;
            rig.song.media[&media].left.clone()
        };
        let (timed, now) = (sound(true), sound(false));
        assert_eq!(timed.len(), now.len(), "{latency}, {arrival}");
        assert!(timed == now, "{latency}, {arrival}");
    }
}

#[test]
fn a_shift_over_a_second_is_cut_to_that_and_told() {
    let mut rig = Rig::new(sweep);
    rig.input_delay = 48_000;
    rig.to(1.0);
    rig.press(Press::Loop(One), 1.0);
    rig.to(2.0);
    assert!(!rig.store.was_limited(), "just a second");
    rig.press(Press::Stop, 2.0);
    rig.press(Press::ClearAll, 2.0);
    rig.to(3.0);
    rig.input_delay = 90_000;
    rig.to(3.5);
    rig.press(Press::Stop, 3.5);
    rig.to(4.0);
    assert!(!rig.store.was_limited(), "a Stop records nothing");
    rig.press(Press::Loop(One), 4.0);
    rig.to(4.5);
    assert!(rig.store.was_limited());
    assert!(!rig.store.was_limited(), "once");
    // Only where a recording or an overdub starts.
    rig.to(6.0);
    rig.press(Press::Loop(One), 6.0);
    rig.to(9.0);
    let state = |rig: &Rig| rig.store.view().loops[0].state;
    assert_eq!(state(&rig), LoopState::Playing);
    assert!(!rig.store.was_limited(), "this ended it");
    rig.press(Press::Stop, 9.0);
    rig.to(12.0);
    assert_eq!(state(&rig), LoopState::Stopped);
    rig.press(Press::Loop(One), 12.0);
    rig.to(12.5);
    assert_eq!(state(&rig), LoopState::Playing);
    assert!(!rig.store.was_limited(), "this played it");
    rig.press(Press::Loop(One), 12.5);
    rig.to(13.0);
    assert_eq!(state(&rig), LoopState::Overdubbing);
    assert!(rig.store.was_limited(), "an overdub");
    let (_, left) = recorded_with(LoopSource::LiveAudio, |i| i.input_delay = 90_000);
    begins(&left, 48_000, "cut");
}

#[test]
fn the_songs_play_and_stop_reach_the_loop_once_each() {
    let mut rig = Rig::one_bar(four_tones);
    // Stop, and nothing sounds; Play, and it is there.
    rig.play(false);
    rig.to(4.1);
    assert_eq!(rig.state(One), LoopState::Stopped);
    assert!(rig.to(5.0).iter().all(|x| x.abs() < 1e-6));
    assert!(rig.store.view().loops[0].on, "the song's Stop leaves it on");
    rig.play(true);
    rig.to(5.1);
    assert_eq!(rig.state(One), LoopState::Playing);
    // The Stop falls into a bypass, and into a restart.
    rig.play(false);
    rig.skip(0.5);
    rig.to(6.0);
    assert_eq!(rig.state(One), LoopState::Stopped);
    rig.play(true);
    rig.to(6.5);
    rig.play(false);
    rig.restart_at(44_100.0);
    rig.to(7.0);
    assert_eq!(rig.state(One), LoopState::Stopped);
    // So does the Play.
    rig.play(true);
    rig.restart_at(SR);
    rig.to(8.0);
    assert_eq!(rig.state(One), LoopState::Playing);
    // Stopped by hand while the song plays: no restart is a Play.
    rig.press(Press::Loop(Two), 8.0);
    rig.to(10.0);
    rig.press(Press::Loop(Two), 10.0);
    rig.to(11.0);
    let kept = rig.song.set.clone();
    rig.clear();
    rig.to(11.5);
    rig.song.set = kept;
    rig.song.show(&rig.store);
    rig.to(12.0);
    let view = rig.store.view().loops[0];
    assert_eq!((view.state, view.on), (LoopState::Stopped, true));
    rig.skip(2.0);
    rig.to(15.0);
    rig.restart();
    rig.to(16.0);
    rig.restart_at(44_100.0);
    rig.to(17.0);
    assert_eq!(rig.state(One), LoopState::Stopped);
    assert_eq!(rig.state(Two), LoopState::Playing);
}

#[test]
fn a_layer_that_is_given_up_is_reported() {
    let mut rig = Rig::one_bar(sweep);
    rig.to(5.0);
    rig.press(Press::Loop(One), 6.0);
    rig.to(7.8);
    let open: BTreeSet<u32> = rig.song.open.iter().map(|c| c.token).collect();
    assert_eq!(open.len(), 1, "chunks of the overdub came");
    rig.press(Press::Stop, 7.8);
    rig.to(9.0);
    let token = open.first().copied().unwrap();
    assert!(rig.song.other.contains(&StoreEvent::LayerDropped { token }));
    assert_eq!(rig.song.done.len(), 1);
    assert_eq!(rig.store.view().loops[0].layers, 1);
}

// Loops in ports of their own.

/// The looper of `rig` as the graph has it.
fn as_effect(rig: &mut Rig) -> PluginEffect {
    let proc = rig.proc.take().unwrap();
    let (back, _) = std::sync::mpsc::channel();
    let (_, audio) = param_queues();
    let info = rig.inst.info();
    PluginEffect::new(PluginInstanceId(1), proc, info, 480, audio, back)
}

/// Runs a block of 480 frames of 0.25: what is in the channel then.
fn block(rig: &mut Rig, fx: &mut PluginEffect, mask: u8) -> Vec<f32> {
    let mut io = StereoBuf::new(480);
    io.left.fill(0.25);
    io.right.fill(0.25);
    fx.set_ports(mask);
    fx.process_block(480, &mut io, None, &rig.info());
    rig.run += 480;
    io.left.to_vec()
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |most, s| most.max(s.abs()))
}

#[test]
fn a_routed_loop_comes_out_of_its_port() {
    // The same loop in the channel and in its port.
    let mut plain = Rig::one_bar(four_tones);
    let mut rig = Rig::one_bar(four_tones);
    let (mut a, mut b) = (as_effect(&mut plain), as_effect(&mut rig));
    let mut most = 0.0;
    for _ in 0..200 {
        let with = block(&mut plain, &mut a, 0);
        assert_eq!(peak(&read(&mut |to| a.read_port(0, to, 480), 480)), 0.0);
        let dry = block(&mut rig, &mut b, 0b01);
        assert!(dry.iter().all(|s| *s == 0.25), "only the input");
        let port = read(&mut |to| b.read_port(0, to, 480), 480);
        for ((with, dry), port) in with.iter().zip(&dry).zip(&port) {
            assert!((with - dry - port).abs() < 1e-6);
        }
        most = peak(&port).max(most);
        // Loop 2 is empty and has no edge, and there is no third.
        for k in [1, 2, u16::MAX] {
            assert_eq!(peak(&read(&mut |to| b.read_port(k, to, 480), 480)), 0.0);
        }
    }
    assert!(most > 0.3, "{most}");
    // Bypassed: silence, and not the last block again.
    assert!(b.read_port(0, &mut StereoBuf::new(480), 480));
    b.skipped();
    assert!(!b.read_port(0, &mut StereoBuf::new(480), 480));
    // Its gate, through the effect.
    block(&mut rig, &mut b, 0b01);
    assert!(b.close_port(0) && !b.close_port(1) && !b.close_port(2));
    block(&mut rig, &mut b, 0b01);
    block(&mut rig, &mut b, 0b01);
    assert_eq!(peak(&read(&mut |to| b.read_port(0, to, 480), 480)), 0.0);
    b.open_ports();
    let heard: Vec<f32> = (0..100)
        .flat_map(|_| {
            block(&mut rig, &mut b, 0b01);
            read(&mut |to| b.read_port(0, to, 480), 480)
        })
        .collect();
    assert!(peak(&heard) > 0.3);
}

#[test]
fn each_loop_can_be_routed_alone() {
    // Two loops that differ, each over a bar of the sweep.
    let play = |routed: u8| {
        let mut rig = Rig::one_bar(sweep);
        rig.wait_for_spares();
        rig.press(Press::Loop(Two), 4.0);
        rig.to(6.0);
        rig.press(Press::Loop(Two), 6.0);
        rig.to(8.0);
        assert_eq!([One, Two].map(|id| rig.state(id)), [LoopState::Playing; 2]);
        rig.routed = routed;
        rig.ports = [Vec::new(), Vec::new()];
        let wet = rig.to(9.0);
        let [one, two] = rig.ports;
        [wet, one, two]
    };
    let near = |a: &[f32], b: &[f32], what: &str| {
        assert_eq!(a.len(), b.len());
        let off = a.iter().zip(b).map(|(a, b)| (a - b).abs());
        assert!(off.fold(0.0, f32::max) < 1e-6, "{what}");
    };
    let [both, none, neither] = play(0b00);
    assert_eq!((peak(&none), peak(&neither)), (0.0, 0.0));
    let [with_two, one, none] = play(0b01);
    assert_eq!(peak(&none), 0.0);
    let [with_one, none, two] = play(0b10);
    assert_eq!(peak(&none), 0.0);
    assert!(peak(&one) > 0.3 && peak(&two) > 0.3);
    near(&with_one, &one, "Loop 1 stays");
    near(&with_two, &two, "Loop 2 stays");
    let sum: Vec<f32> = one.iter().zip(&two).map(|(a, b)| a + b).collect();
    near(&both, &sum, "both");
}

#[test]
fn a_looper_that_is_not_ready_hands_out_silence() {
    // No loops.
    let mut rig = Rig::new(sweep);
    rig.routed = 0b11;
    rig.to(0.5);
    assert_eq!((peak(&rig.ports[0]), peak(&rig.ports[1])), (0.0, 0.0));
    // No engine: another effect has it.
    let mut rig = Rig::one_bar(four_tones);
    let mut second = LooperInstance::new(Arc::clone(&rig.store));
    let first = rig.proc.replace(second.activate(SR, 480).unwrap()).unwrap();
    rig.routed = 0b01;
    rig.to(4.5);
    assert_eq!(peak(&rig.ports[0]), 0.0);
    assert!(!rig.proc.as_mut().unwrap().close_port(0));
    second.deactivate(rig.proc.replace(first).unwrap());
    rig.to(5.0);
    assert!(peak(&rig.ports[0]) > 0.3);
    // The loop is not ready at the new rate.
    rig.store.hold_conversion(true);
    rig.restart_at(44_100.0);
    rig.ports[0].clear();
    rig.to(5.6);
    assert_eq!(peak(&rig.ports[0]), 0.0);
    rig.store.hold_conversion(false);
    rig.to(6.4);
    assert!(peak(&rig.ports[0]) > 0.3);
}

#[test]
fn the_gate_is_as_long_as_the_renderer_waits() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for routed in [0b01, 0b00] {
            let mut rig = Rig::one_bar(four_tones);
            rig.restart_at(rate);
            rig.routed = routed;
            rig.to(5.1);
            let sound = |rig: &mut Rig, seconds: f64| {
                rig.ports[0].clear();
                let wet = rig.to(rig.now() + seconds);
                if routed == 0 {
                    wet
                } else {
                    rig.ports[0].clone()
                }
            };
            let wait = (rate * PORT_FADE_SECONDS).ceil() as usize;
            assert!(rig.proc.as_mut().unwrap().close_port(0));
            let down = sound(&mut rig, 0.3);
            assert!(peak(&down[wait / 2..wait]) > 0.01, "{rate}");
            // The input's own rounding aside.
            assert!(peak(&down[wait..]) < 1e-7, "{rate}");
            assert!(!rig.proc.as_mut().unwrap().close_port(0));
            rig.proc.as_mut().unwrap().open_ports();
            assert!(peak(&sound(&mut rig, 0.3)) > 0.3, "{rate}");
        }
    }
}

#[test]
fn a_restart_opens_the_gates() {
    // At its rate it keeps its engine; at another it gets a new one.
    for rate in [SR, 44_100.0] {
        let mut rig = Rig::one_bar(four_tones);
        rig.routed = 0b01;
        rig.to(4.5);
        assert!(rig.proc.as_mut().unwrap().close_port(0));
        rig.to(4.6);
        rig.ports[0].clear();
        rig.to(4.9);
        assert_eq!(peak(&rig.ports[0]), 0.0);
        rig.restart_at(rate);
        rig.to(5.2);
        assert!(peak(&rig.ports[0]) > 0.3, "{rate}");
    }
}

#[test]
fn the_loopers_ports_are_not_listed() {
    let store = Arc::new(LoopStore::new());
    let inst = LooperInstance::new(store);
    let outputs = &inst.info().outputs;
    assert_eq!((outputs.len(), outputs[0].channels), (1, 2));
    let row = builtin_rows()
        .into_iter()
        .find(|r| r.plugin.id == LOOPER_ID);
    assert_eq!(row.unwrap().plugin, looper_ref());
}

// In a host.

struct Hosted {
    b: Builder,
    song: SeqId,
    slot: PluginInstanceId,
    strip: StripId,
    host: PluginHost,
    engine: Engine,
    be: OfflineBackend,
}

impl Hosted {
    /// The demo song with a looper on the synth's strip, playing.
    fn new() -> Hosted {
        let doc = demo_document().unwrap();
        let song = find_sequence(&doc, "Song").unwrap();
        let mut b = Builder::from_doc(doc);
        let strip = b.strip_of(StripKind::BuiltinSynth).unwrap();
        let slot = b.insert(strip, looper_ref()).unwrap();
        let mut host = PluginHost::new(SR, 512).unwrap();
        host.sync(b.doc());
        let r = host.wait_ready(Duration::from_secs(30));
        assert_eq!(r.loaded, [slot], "{:?}", r.failed);
        let sinks = OfflineSinks::new(1 << 16).with_tone();
        let (mut engine, r) = Engine::new(EngineConfig::new(SR), Box::new(sinks)).unwrap();
        engine.set_insert_factory(Box::new(host.factory()));
        let mut be = OfflineBackend::new(SR, 512);
        be.start(r).unwrap();
        engine.load(b.doc(), song).unwrap();
        engine.play().unwrap();
        Hosted {
            b,
            song,
            slot,
            strip,
            host,
            engine,
            be,
        }
    }

    fn store(&self) -> Arc<LoopStore> {
        self.host.looper(self.slot).unwrap()
    }

    /// Takes an edited song, as the app does.
    fn edit(&mut self, b: Builder) {
        self.b = b;
        self.host.sync(self.b.doc());
        self.engine.load(self.b.doc(), self.song).unwrap();
    }

    fn mixer(&mut self, cmd: MixerCmd) {
        let mut b = Builder::from_doc(self.b.doc().clone());
        b.mixer(cmd).unwrap();
        self.edit(b);
    }

    /// Blocks, with the main thread's service after each.
    fn run(&mut self, blocks: usize) -> f32 {
        let mut peak = 0.0f32;
        for _ in 0..blocks {
            peak = peak.max(self.be.block(512));
            let doc = self.b.doc().clone();
            self.host
                .service(&mut self.engine, &doc, self.song)
                .unwrap();
        }
        peak
    }

    /// Runs until `ready`: the engine gives an effect back from a thread of
    /// its own, some real time later.
    fn run_until(&mut self, ready: impl Fn(&Hosted) -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !ready(self) {
            assert!(Instant::now() < until, "it never came");
            self.run(1);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Records two seconds or so of the synth, then stops the song: the
    /// loop alone plays on.
    fn record(&mut self) {
        let store = self.store();
        let mut set = LoopSet::new(self.song);
        set.with_song = false;
        set.loops[0].unit = LoopUnit::Free;
        store.show(&set, &|_| None);
        assert!(store.press(Press::Loop(One), 0));
        wait_for(|| store.spare_chunks() == 8);
        self.run(150);
        assert!(store.press(Press::Loop(One), 0));
        self.run(20);
        self.engine.stop().unwrap();
        self.run(400);
        assert_eq!(store.view().loops[0].state, LoopState::Playing);
        assert!(self.run(200) > 0.01, "the loop is heard");
    }
}

#[test]
fn moving_the_insert_and_removing_then_undoing_keep_the_loop() {
    let mut h = Hosted::new();
    h.record();
    let store = h.store();
    let frames = store.view().loops[0].frames;
    // To the master strip.
    let master = h.b.strip_of(StripKind::Master).unwrap();
    let slot = h.slot;
    h.mixer(MixerCmd::MoveInsert {
        slot,
        strip: master,
        index: 0,
    });
    h.run(20);
    assert!(h.run(200) > 0.01, "moved");
    assert!(Arc::ptr_eq(&h.store(), &store));
    // Removed, and gone from the engine; then undone.
    let with = h.b.doc().clone();
    h.mixer(MixerCmd::RemoveInsert { slot });
    h.run(100);
    assert!(h.run(100) < 1e-4, "removed");
    h.run_until(|h| h.host.retiring() == 0);
    h.edit(Builder::from_doc(with.clone()));
    h.run_until(|h| h.host.live_count() > 0);
    h.run(20);
    assert!(h.run(200) > 0.01, "back");
    // Undone before the engine let go of it.
    h.mixer(MixerCmd::RemoveInsert { slot });
    h.edit(Builder::from_doc(with));
    // Its thread lets go when it gets to it, however fast the blocks come.
    let until = Instant::now() + Duration::from_secs(20);
    while h.run(50) < 0.01 {
        assert!(Instant::now() < until, "it never came back");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(Arc::ptr_eq(&h.store(), &store));
    let view = store.view().loops[0];
    assert_eq!((view.layers, view.frames), (1, frames));
}

#[test]
fn a_bypassed_looper_keeps_its_loop() {
    let mut h = Hosted::new();
    h.record();
    let slot = h.slot;
    h.mixer(MixerCmd::SetBypass { slot, bypass: true });
    h.run(50);
    assert!(h.run(100) < 1e-4, "bypassed");
    h.mixer(MixerCmd::SetBypass {
        slot,
        bypass: false,
    });
    h.run(50);
    assert!(h.run(200) > 0.01);
    assert_eq!(h.store().view().loops[0].layers, 1);
}

#[test]
fn another_rate_reaches_the_hosted_loop() {
    let mut h = Hosted::new();
    h.record();
    let frames = h.store().view().loops[0].frames as f64;
    h.host.reconfigure(44_100.0, 512);
    h.engine.restart_instance(h.slot);
    h.engine.load(h.b.doc(), h.song).unwrap();
    h.run_until(|h| h.store().view().loops[0].frames as f64 != frames);
    let view = h.store().view().loops[0];
    let want = (frames * 44_100.0 / 48_000.0).round();
    assert_eq!((view.layers, view.frames as f64), (1, want));
    assert_eq!(view.state, LoopState::Playing);
}

#[test]
fn a_bounce_plays_from_a_place_of_its_own_and_takes_no_press() {
    // The song's first bar at frame 100 000, as the song's own clock counts.
    let zero = BlockInfo {
        playing: true,
        frame: 100_000,
        ..BlockInfo::default()
    };
    // Plays from `beats` on, which is `from` frames after that bar.
    let play = |from: i64, counts: bool| {
        let song = Rig::one_bar(four_tones).song;
        let mut rig = Rig::new(|_| 0.0);
        rig.song = song;
        rig.song.show(&rig.store);
        rig.playing = false;
        rig.to(0.1);
        if counts {
            rig.store.play_from(zero);
            assert!(!rig.store.press(Press::Loop(One), 0));
            assert!(!rig.store.press(Press::ClearAll, 0));
        }
        rig.frame = Some((100_000 + from) as u64);
        rig.beats = from as f64 / 24_000.0;
        rig.play(true);
        let wet = rig.to(6.1);
        assert_eq!(rig.store.view().loops[0].layers, 1);
        assert_eq!(rig.store.view().loops[1].state, LoopState::Empty);
        wet
    };
    let whole = play(0, false);
    assert!(whole.iter().any(|s| s.abs() > 0.1));
    assert!(play(0, true) == whole);
    let later = play(30_123, true);
    assert!(later[240..200_000] == whole[30_363..230_123]);
    let early = play(-70_321, true);
    assert!(early[..70_321].iter().all(|s| *s == 0.0));
    assert!(early[70_321..] == whole[..early.len() - 70_321]);
}

#[test]
fn a_bounce_passes_the_strips_own_sound() {
    // A bounce has a host of its own, whose loops nobody filled.
    let play = |doc: &Document, song, host: Option<&PluginHost>| {
        let sinks = OfflineSinks::new(1 << 16).with_tone();
        let (mut engine, r) = Engine::new(EngineConfig::new(SR), Box::new(sinks)).unwrap();
        if let Some(host) = host {
            engine.set_insert_factory(Box::new(host.factory()));
        }
        let mut be = OfflineBackend::new(SR, 512);
        be.start(r).unwrap();
        engine.load(doc, song).unwrap();
        engine.play().unwrap();
        let mut out = Vec::new();
        for _ in 0..200 {
            be.block(512);
            out.extend_from_slice(be.output(512).0);
        }
        out
    };
    let h = Hosted::new();
    let mut host = PluginHost::new(SR, 512).unwrap();
    host.set_offline_render(true);
    host.sync(h.b.doc());
    host.wait_ready(Duration::from_secs(30));
    let wet = play(h.b.doc(), h.song, Some(&host));
    let dry = play(&demo_document().unwrap(), h.song, None);
    assert!(dry.iter().any(|x| *x != 0.0));
    assert!(wet == dry);
}

#[test]
fn the_looper_is_in_the_catalogue_and_a_song_with_one_opens() {
    let rows = builtin_rows();
    let listed: Vec<_> = rows.iter().filter(|r| r.plugin.id == LOOPER_ID).collect();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].plugin, looper_ref());
    let names: Vec<&str> = rows.iter().map(|r| r.plugin.name.as_str()).collect();
    assert!(names.is_sorted(), "{names:?}");
    // It can be named, as `mixer.add_insert` does.
    assert_eq!(builtin_ref(LOOPER_ID), Some(looper_ref()));
    assert_eq!(category_word(LOOPER_ID), Some("delay"));
    let h = Hosted::new();
    assert_eq!(h.host.failure(h.slot), None);
    assert!(h.host.looper(h.slot).is_some());
    assert!(h.host.looper(PluginInstanceId(u64::MAX)).is_none());
    assert_eq!(h.b.doc().mixer().strip(h.strip).unwrap().inserts.len(), 1);
    // The song and the engine agree on how many layers there can be.
    const { assert!(MAX_LAYERS == core_model::looper::MAX_LAYERS) };
}
