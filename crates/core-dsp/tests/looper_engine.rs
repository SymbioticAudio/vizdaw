//! The loop engine: what it records, layers and plays, frame by frame.
//!
//! The last 5 ms of a layer are blended into its start, so tests that
//! compare a layer with the input leave those frames ([`FADE`]) out. For a
//! held sound it is the last 100 ms ([`LONG`]).

use core_dsp::looper::{
    BlockFacts, CHUNK_FRAMES, Chunk, Grid, LayerAudio, LayerFacts, LengthSpec, LoadedLayer,
    LoadedLoop, LoopEngine, LoopId, LoopOut, LoopSource, LoopState, MAX_LAYERS, Options, Out, Port,
    Press, SharedChunk, Shifts, StopAt, TimedPress, Unit,
};
use core_dsp::testing::noise;

use LoopId::{One, Two};

const SR: f64 = 48_000.0;
/// A beat at 120 BPM and [`SR`].
const BEAT: u64 = 24_000;
/// 5 ms at [`SR`].
const FADE: usize = 240;
/// 100 ms at [`SR`].
const LONG: usize = 4_800;

const AUTO_BEATS: LengthSpec = LengthSpec {
    unit: Unit::Beats,
    count: 0,
};
const FREE: LengthSpec = LengthSpec {
    unit: Unit::Free,
    count: 0,
};

fn options() -> Options {
    Options {
        take_turns: false,
        stop_at: StopAt::Now,
        with_song: true,
    }
}

/// The same shift for whatever is live.
fn both(shift: i64) -> Shifts {
    Shifts {
        audio: shift,
        instrument: shift,
    }
}

/// A host that hands out memory and keeps all that comes back.
struct Host {
    chunks: usize,
    taken: usize,
    places: usize,
    /// The layers handed out.
    given: usize,
    refuse: bool,
    out: Vec<Out>,
}

impl Port for Host {
    fn chunk(&mut self) -> Option<SharedChunk> {
        if self.taken == self.chunks {
            return None;
        }
        self.taken += 1;
        Some(Chunk::silent())
    }
    fn layer(&mut self) -> Option<LayerAudio> {
        self.given += 1;
        Some(LayerAudio::with_capacity(self.places))
    }
    fn send(&mut self, o: Out) -> Result<(), Out> {
        if self.refuse {
            return Err(o);
        }
        self.out.push(o);
        Ok(())
    }
}

/// A finished layer as the host saw it.
#[derive(Debug, PartialEq)]
struct Got {
    id: LoopId,
    left: Vec<f32>,
    right: Vec<f32>,
    facts: LayerFacts,
}

/// A song: its place at run frame `run` is `beats`.
#[derive(Clone, Copy)]
struct Song {
    playing: bool,
    run: u64,
    beats: f64,
    bpm: f64,
    per_bar: u16,
    /// The song's own loop, in beats from 0.
    wrap: Option<f64>,
}

struct Rig {
    engine: LoopEngine,
    host: Host,
    rate: f64,
    run: u64,
    block: usize,
    shift: i64,
    arrival: u64,
    song: Song,
    input: Box<dyn Fn(u64) -> f32>,
    /// Presses with the run at which each is delivered.
    due: Vec<(u64, TimedPress)>,
    /// The next block says so.
    jumped: bool,
    started: bool,
    stopped: bool,
    /// The last turn of the song's own loop seen.
    turn: u64,
    /// Which loops have a buffer of their own. None: [`LoopEngine::process`].
    routed: Option<[bool; 2]>,
    /// What came in those buffers, and all that came out in the channel.
    ports: [Vec<f32>; 2],
    main: Vec<f32>,
}

impl Rig {
    /// A song playing from beat 0 at run 0.
    fn at_rate(rate: f64, input: impl Fn(u64) -> f32 + 'static) -> Rig {
        let mut engine = LoopEngine::new(rate);
        engine.set_options(options());
        for id in [One, Two] {
            engine.set_length(id, AUTO_BEATS);
        }
        Rig {
            engine,
            host: Host {
                chunks: usize::MAX,
                taken: 0,
                places: 2_000,
                given: 0,
                refuse: false,
                out: Vec::new(),
            },
            rate,
            run: 0,
            block: 480,
            shift: 0,
            arrival: 0,
            song: Song {
                playing: true,
                run: 0,
                beats: 0.0,
                bpm: 120.0,
                per_bar: 4,
                wrap: None,
            },
            input: Box::new(input),
            due: Vec::new(),
            jumped: false,
            started: false,
            stopped: false,
            turn: 0,
            routed: None,
            ports: [Vec::new(), Vec::new()],
            main: Vec::new(),
        }
    }

    fn new(input: impl Fn(u64) -> f32 + 'static) -> Rig {
        Rig::at_rate(SR, input)
    }

    fn stopped(input: impl Fn(u64) -> f32 + 'static) -> Rig {
        let mut rig = Rig::new(input);
        rig.song.playing = false;
        rig
    }

    fn press(&mut self, press: Press, run: u64) {
        self.press_late(press, run, 0);
    }

    fn press_late(&mut self, press: Press, run: u64, late: u64) {
        self.due.push((
            run + late,
            TimedPress {
                press,
                run,
                source: LoopSource::LiveAudio,
            },
        ));
    }

    fn facts(&mut self) -> BlockFacts {
        let s = self.song;
        let quarter = self.rate * 60.0 / s.bpm;
        let mut beats = s.beats;
        if s.playing {
            beats += (self.run - s.run) as f64 / quarter;
        }
        if let Some(wrap) = s.wrap {
            let turn = (beats / wrap + 1e-9).floor();
            self.jumped |= turn as u64 != self.turn;
            self.turn = turn as u64;
            beats -= turn * wrap;
        }
        let bar = f64::from(s.per_bar);
        BlockFacts {
            run: self.run,
            playing: s.playing,
            beats,
            bar_start_beats: (beats / bar + 1e-9).floor() * bar,
            grid: Grid {
                bpm: s.bpm,
                sample_rate: self.rate,
                quarters_per_beat: 1.0,
                beats_per_bar: s.per_bar,
            },
            jumped: std::mem::take(&mut self.jumped),
            song_started: std::mem::take(&mut self.started),
            song_stopped: std::mem::take(&mut self.stopped),
            shift: both(self.shift),
            arrival: self.arrival,
        }
    }

    /// Runs to run frame `to` and returns what the loops added.
    fn to(&mut self, to: u64) -> Vec<f32> {
        let mut wet = Vec::new();
        while self.run < to {
            let n = self.block.min((to - self.run) as usize);
            let end = self.run + n as u64;
            let engine = &mut self.engine;
            self.due.retain(|(at, p)| {
                let now = *at < end;
                if now {
                    engine.press(*p);
                }
                !now
            });
            let facts = self.facts();
            let dry: Vec<f32> = (self.run..end).map(&self.input).collect();
            let (mut l, mut r) = (dry.clone(), dry.clone());
            if let Some(routed) = self.routed {
                // Left over from before: all of it is to be written.
                let mut bufs = [(); 2].map(|()| (vec![9.0f32; n], vec![9.0f32; n]));
                let mut on = routed.into_iter();
                let outs = bufs.each_mut().map(|(left, right)| {
                    let out = LoopOut { left, right };
                    on.next().unwrap().then_some(out)
                });
                self.engine
                    .process_split(&mut l, &mut r, &facts, &mut self.host, outs);
                for ((on, port), (left, right)) in routed.iter().zip(&mut self.ports).zip(&bufs) {
                    assert_eq!(left, right);
                    if *on {
                        port.extend(left);
                    }
                }
            } else {
                self.engine.process(&mut l, &mut r, &facts, &mut self.host);
            }
            assert_eq!(l, r);
            self.main.extend(&l);
            wet.extend(l.iter().zip(&dry).map(|(o, d)| o - d));
            self.run = end;
        }
        wet
    }

    /// Runs on for a while, so that finished layers are handed out.
    fn settle(&mut self) {
        self.to(self.run + 2 * self.rate as u64);
    }

    fn song_stop(&mut self) {
        self.song.beats = self.facts().beats;
        self.song.playing = false;
        self.stopped = true;
    }

    fn song_play(&mut self, beats: f64) {
        self.locate(beats);
        self.song.playing = true;
        self.jumped = false;
        self.started = true;
    }

    fn locate(&mut self, beats: f64) {
        self.song.run = self.run;
        self.song.beats = beats;
        self.jumped = true;
    }

    fn layers(&self) -> Vec<Got> {
        let mut got = Vec::new();
        for o in &self.host.out {
            let Out::LayerDone {
                layer,
                id,
                frames,
                facts,
            } = o
            else {
                continue;
            };
            let (mut left, mut right) = (vec![0.0; *frames as usize], vec![0.0; *frames as usize]);
            let mut seen = Vec::new();
            for o in &self.host.out {
                if let Out::LayerChunk {
                    layer: of,
                    index,
                    chunk,
                } = o
                {
                    if of != layer {
                        continue;
                    }
                    assert!(!seen.contains(index), "chunk {index} sent twice");
                    seen.push(*index);
                    let at = *index as usize * CHUNK_FRAMES;
                    let n = CHUNK_FRAMES.min(left.len().saturating_sub(at));
                    left[at..at + n].copy_from_slice(&chunk.left[..n]);
                    right[at..at + n].copy_from_slice(&chunk.right[..n]);
                }
            }
            got.push(Got {
                id: *id,
                left,
                right,
                facts: *facts,
            });
        }
        got
    }

    fn state(&self, id: LoopId) -> LoopState {
        self.engine.view(id).state
    }

    /// Records loop `id` from `from` for `beats` beats, on the beat.
    fn record(&mut self, id: LoopId, from: u64, beats: u64) {
        let beat = (self.rate * 60.0 / self.song.bpm) * beats as f64;
        self.press(Press::Loop(id), from);
        self.press(Press::Loop(id), from + beat.round() as u64);
    }
}

/// Noise that dips every 50 ms, so that no join is a long one. The dips are
/// not on the beat.
fn hash(run: u64) -> f32 {
    let dip = (1_000..1_384).contains(&(run % 2_400));
    steady(run) * if dip { 0.002 } else { 1.0 }
}

/// Noise as loud all the time: a held sound.
fn steady(run: u64) -> f32 {
    let mut x = run.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    ((x >> 40) as f64 / 16_777_216.0 - 0.5) as f32
}

fn on(from: u64, to: u64, f: impl Fn(u64) -> f32 + 'static) -> impl Fn(u64) -> f32 {
    move |run| {
        if (from..to).contains(&run) {
            f(run)
        } else {
            0.0
        }
    }
}

#[track_caller]
fn same(a: &[f32], b: &[f32], within: f32) {
    assert_eq!(a.len(), b.len());
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        assert!((a - b).abs() <= within, "frame {i}: {a} against {b}");
    }
}

fn input(from: u64, n: u64) -> Vec<f32> {
    (from..from + n).map(hash).collect()
}

#[test]
fn a_late_press_trims_and_an_early_one_finishes_the_length() {
    for off in [2_000i64, -2_000, 0] {
        let mut rig = Rig::new(on(0, 8 * BEAT, hash));
        rig.press(Press::Loop(One), BEAT);
        let end = 7 * BEAT;
        rig.press(Press::Loop(One), end.checked_add_signed(off).unwrap());
        rig.to(end - 480);
        let want = if off < 0 {
            LoopState::Finishing
        } else {
            LoopState::Recording
        };
        assert_eq!(rig.state(One), want);
        rig.to(8 * BEAT);
        assert_eq!(rig.state(One), LoopState::Playing);
        let view = rig.engine.view(One);
        assert_eq!((view.len_beats, view.frames), (Some(6), 6 * BEAT));
        // It plays on in its place, whenever it was pressed.
        let wet = rig.to(13 * BEAT);
        let layers = rig.layers();
        assert_eq!(layers.len(), 1);
        let layer = &layers[0];
        assert_eq!(layer.left.len() as u64, 6 * BEAT);
        let keep = layer.left.len() - FADE;
        assert_eq!(layer.left[..keep], input(BEAT, 6 * BEAT)[..keep]);
        assert_eq!(layer.facts.beats, Some(6));
        assert!(layer.facts.first);
        assert_eq!(wet, layer.left[BEAT as usize..], "{off}");
    }
}

#[test]
fn the_start_reaches_back_to_the_beat() {
    let mut rig = Rig::new(|run| if run % BEAT == 0 { 1.0 } else { 0.0 });
    rig.press(Press::Loop(One), BEAT + 1_440);
    rig.press(Press::Loop(One), 3 * BEAT);
    rig.to(3 * BEAT);
    rig.settle();
    let left = &rig.layers()[0].left;
    let clicks: Vec<_> = (0..left.len()).filter(|&i| left[i] == 1.0).collect();
    assert_eq!(clicks, [0, BEAT as usize]);
}

#[test]
fn an_early_press_waits_for_the_beat() {
    let mut rig = Rig::new(hash);
    rig.press(Press::Loop(One), BEAT - 3_000);
    rig.press(Press::Loop(One), 3 * BEAT);
    rig.to(BEAT);
    assert_eq!(rig.state(One), LoopState::Waiting);
    rig.to(BEAT + 480);
    assert_eq!(rig.state(One), LoopState::Recording);
    rig.to(3 * BEAT);
    rig.settle();
    assert_eq!(rig.layers()[0].left[..1_000], input(BEAT, 1_000)[..]);
}

#[test]
fn a_press_delivered_late_gives_the_same_loop() {
    for shift in [0, 700] {
        let made = |late: u64| {
            let mut rig = Rig::new(hash);
            rig.shift = shift;
            // A round of 4 beats from beat 1; the overdub opens in round 2
            // and closes 104 ms into round 4.
            let lp = Press::Loop(One);
            rig.press_late(lp, BEAT + 900, late);
            rig.press_late(lp, 5 * BEAT + 1_300, late);
            rig.press_late(lp, 7 * BEAT + 5_000, late);
            rig.press_late(lp, 13 * BEAT + 5_000, late);
            // Loop 2 closes just before its round ends.
            let lp = Press::Loop(Two);
            rig.press_late(lp, 15 * BEAT - 3_000, late);
            rig.press_late(lp, 17 * BEAT - 2_500, late);
            rig.press_late(lp, 18 * BEAT, late);
            rig.press_late(lp, 21 * BEAT - 2_000, late);
            rig.to(22 * BEAT);
            rig.settle();
            rig.layers()
        };
        let want = made(0);
        let ids: Vec<_> = want.iter().map(|l| l.id).collect();
        assert_eq!(ids, [One, One, One, One, Two, Two, Two]);
        for late in [1, 480, 4_096] {
            let got = made(late);
            same_layers(&got, &want, &format!("{late} late, shift {shift}"));
        }
    }
}

#[test]
fn a_stop_delivered_late_drops_the_same_round() {
    for late in [0, 4_096] {
        let mut rig = Rig::new(hash);
        rig.record(One, BEAT, 2);
        rig.press(Press::Loop(One), 4 * BEAT);
        // Rounds from beats 3, 5, 7: Stop in the last frames of the second.
        rig.press_late(Press::Stop, 7 * BEAT - 1_000, late);
        rig.to(8 * BEAT);
        rig.settle();
        assert_eq!(rig.state(One), LoopState::Stopped);
        assert_eq!(rig.layers().len(), 2, "late by {late}");
        assert_eq!(rig.engine.view(One).layers, 2);
    }
}

#[test]
fn free_keeps_the_exact_length() {
    let mut rig = Rig::new(on(0, 90_000, hash));
    rig.engine.set_length(One, FREE);
    rig.press(Press::Loop(One), 10_123);
    rig.press(Press::Loop(One), 10_123 + 65_431);
    rig.to(90_000);
    rig.settle();
    let layers = rig.layers();
    assert_eq!(layers[0].left.len(), 65_431);
    assert_eq!(layers[0].left[..65_000], input(10_123, 65_000)[..]);
    assert_eq!(layers[0].facts.beats, None);
    let view = rig.engine.view(One);
    assert_eq!((view.len_beats, view.frames), (None, 65_431));
}

#[test]
fn a_set_length_ends_by_itself() {
    let mut rig = Rig::new(hash);
    rig.engine.set_length(
        One,
        LengthSpec {
            unit: Unit::Bars,
            count: 2,
        },
    );
    rig.press(Press::Loop(One), BEAT);
    // Pressed for that same end: not an overdub.
    rig.press(Press::Loop(One), 9 * BEAT + 3_000);
    rig.to(9 * BEAT + 4_800);
    assert_eq!(rig.state(One), LoopState::Playing);
    rig.settle();
    assert_eq!(rig.layers().len(), 1);
    assert_eq!(rig.layers()[0].left.len() as u64, 8 * BEAT);
}

#[test]
fn each_overdub_round_is_a_layer_and_a_silent_one_is_not() {
    // Rounds of 2 beats from beat 1. Sound in round 1 (the loop), 2 and 4.
    let loud = |run: u64| matches!(run / BEAT, 1 | 2 | 3 | 7);
    let mut rig = Rig::new(move |run| if loud(run) { hash(run) } else { 0.0005 });
    rig.record(One, BEAT, 2);
    rig.press(Press::Loop(One), 3 * BEAT + 4_800);
    rig.press(Press::Loop(One), 9 * BEAT - 4_800);
    rig.to(9 * BEAT);
    assert_eq!(rig.engine.view(One).layers, 3);
    rig.settle();
    let layers = rig.layers();
    assert_eq!(layers.len(), 3);
    // Opened 4,800 frames into its round, after a fade before the press.
    let second = &layers[1].left;
    assert!(second[..4_800 - FADE].iter().all(|&s| s == 0.0));
    let from = 3 * BEAT + 4_800;
    assert_eq!(second[4_800..BEAT as usize], input(from, BEAT - 4_800)[..]);
    let third = &layers[2].left;
    assert_eq!(third[..BEAT as usize], input(7 * BEAT, BEAT)[..]);
    assert!(!layers[1].facts.first && !layers[2].facts.first);
    // All three sound together.
    rig.input = Box::new(|_| 0.0);
    rig.to(21 * BEAT);
    let wet = rig.to(22 * BEAT);
    let sum: Vec<f32> = (0..BEAT as usize)
        .map(|i| layers[0].left[i] + second[i] + third[i])
        .collect();
    same(&wet, &sum, 1e-6);
}

#[test]
fn undone_layers_are_silent_and_come_back() {
    let mut rig = Rig::new(on(0, 5 * BEAT, hash));
    rig.record(One, BEAT, 2);
    rig.press(Press::Loop(One), 3 * BEAT + 4_800);
    rig.press(Press::Loop(One), 5 * BEAT);
    rig.to(7 * BEAT);
    let both = rig.to(9 * BEAT);
    rig.engine.set(One, false, false, 1.0, 1);
    rig.to(11 * BEAT);
    let first = rig.to(13 * BEAT);
    let layers = rig.layers();
    same(&first, &layers[0].left, 0.0);
    rig.engine.set(One, false, false, 1.0, 2);
    rig.to(15 * BEAT);
    assert_eq!(rig.to(17 * BEAT), both);
    // A new overdub drops the undone layer.
    rig.engine.set(One, false, false, 1.0, 1);
    rig.input = Box::new(hash);
    rig.press(Press::Loop(One), 17 * BEAT);
    rig.press(Press::Loop(One), 19 * BEAT);
    rig.to(19 * BEAT + 480);
    assert_eq!(rig.engine.view(One).layers, 2);
    let retired = |o: &&Out| matches!(o, Out::Retired(_));
    assert_eq!(rig.host.out.iter().filter(retired).count(), 1);
}

/// Loop 1 has 4 beats, loop 2 has 6; each has a click on its first frame.
fn meets(wrap: Option<f64>, bpm: f64) {
    const RATE: f64 = 8_000.0;
    let beat = RATE * 60.0 / bpm;
    let at = move |b: f64| (b * beat).round() as u64;
    let marks = [at(4.0), at(8.0)];
    let mut rig = Rig::at_rate(RATE, move |run| {
        if run == marks[0] {
            0.25
        } else if run == marks[1] {
            0.5
        } else {
            0.0
        }
    });
    rig.block = 500;
    rig.song.bpm = bpm;
    rig.song.wrap = wrap;
    rig.press(Press::Loop(One), marks[0]);
    rig.press(Press::Loop(Two), marks[1]);
    rig.press(Press::Loop(Two), at(14.0));
    rig.to(at(14.0));
    // They start together every 12 beats, first at beat 20.
    let near = |run: u64, start: f64, len: f64| {
        let k = ((run as f64 / beat - start) / len).round();
        (run as f64 - (start + k * len) * beat).abs()
    };
    let (mut ones, mut twos, mut both) = (0, 0, 0);
    let end = at(20.0 + 12.0 * 1_000.0);
    while rig.run < end {
        let from = rig.run;
        for (i, s) in rig.to((from + 50_000).min(end)).into_iter().enumerate() {
            let run = from + i as u64;
            // In a round a frame shorter or longer than the layer, its last
            // 5 ms are read between frames, and a click has ripples.
            if s.abs() < 0.001 {
                continue;
            }
            let (one, two) = (near(run, 4.0, 4.0) <= 1.0, near(run, 8.0, 6.0) <= 1.0);
            // Fades scale a click, never move it.
            assert!(one || two, "{s} at {run}");
            ones += u32::from(one && s != 0.5);
            twos += u32::from(two && s >= 0.5);
            both += u32::from(one && two && s == 0.75);
        }
    }
    assert!(ones >= 2_999 && twos >= 1_999, "{ones} {twos}");
    if at(1.0) as f64 == beat {
        assert_eq!(both, 1_000);
    }
}

#[test]
fn four_against_six_meets_every_twelve_beats_for_1000_rounds() {
    meets(None, 120.0);
    meets(Some(16.0), 120.0);
    // A beat of 4,102.56 frames.
    meets(None, 117.0);
}

/// Every wrap of a cycle of so many and a half beats leaves both loops half a
/// beat off: they move the same way.
#[test]
fn a_cycle_of_half_beats_does_not_part_the_loops() {
    for (rate, bpm, cycle) in [
        (96_000.0, 133.33, 4.5),
        (44_100.0, 133.33, 3.5),
        (44_100.0, 97.0, 8.5),
        (44_100.0, 97.0, 4.5),
        (48_000.0, 120.0, 3.5),
        (48_000.0, 119.7, 4.25),
    ] {
        let beat = rate * 60.0 / bpm;
        let at = move |b: f64| (b * beat).round() as u64;
        let mut rig = Rig::at_rate(rate, |_| 0.1);
        rig.block = 1_024;
        rig.song.bpm = bpm;
        rig.record(One, at(4.0), 4);
        rig.record(Two, at(9.0), 6);
        rig.to(at(17.0));
        // Loop 2 against Loop 1, in beats.
        let apart = |rig: &Rig| {
            let [one, two] = [One, Two].map(|id| f64::from(rig.engine.view(id).position));
            // Over the 2 beats that go into both.
            (two * 6.0 - one * 4.0).rem_euclid(2.0)
        };
        let before = apart(&rig);
        rig.song.wrap = Some(cycle);
        rig.locate(0.0);
        for _ in 0..300 {
            rig.to(rig.run + at(cycle));
            let off = (apart(&rig) - before + 1.0).rem_euclid(2.0) - 1.0;
            assert!(
                off.abs() < 0.01,
                "{rate} {bpm} {cycle}: {off} beats after {} beats",
                rig.run as f64 / beat
            );
        }
    }
}

#[test]
fn a_jump_moves_a_beat_loop_by_less_than_a_beat_and_a_free_loop_not_at_all() {
    let mut rig = Rig::new(on(0, 6 * BEAT, hash));
    rig.engine.set_length(Two, FREE);
    rig.press(Press::Loop(One), BEAT);
    rig.press(Press::Loop(Two), 3 * BEAT);
    rig.press(Press::Loop(Two), 5 * BEAT + 777);
    rig.to(8 * BEAT);
    let layers = rig.layers();
    let (one, two) = (&layers[0].left, &layers[1].left);
    // From beat 8 to 40.25: loop 1 moves on by a quarter of a beat.
    rig.locate(40.25);
    let now = rig.run;
    rig.to(now + 480);
    let wet = rig.to(now + 4 * BEAT);
    let want: Vec<f32> = (now + 480..now + 4 * BEAT)
        .map(|run| {
            let a = (run + BEAT / 4 - BEAT) as usize % one.len();
            let b = (run - 3 * BEAT) as usize % two.len();
            one[a] + two[b]
        })
        .collect();
    same(&wet, &want, 1e-6);
    // A jump by whole beats moves nothing.
    rig.locate(7.0 + 40.25);
    rig.song.beats = 100.0 + (40.25 + 4.0f64).fract();
    let from = rig.run;
    let wet = rig.to(from + 1_000);
    let want: Vec<f32> = (from..from + 1_000)
        .map(|run| {
            let a = (run + BEAT / 4 - BEAT) as usize % one.len();
            let b = (run - 3 * BEAT) as usize % two.len();
            one[a] + two[b]
        })
        .collect();
    same(&wet, &want, 1e-6);
}

#[test]
fn a_small_shift_waits_for_the_rounds_end() {
    let mut rig = Rig::new(on(0, 3 * BEAT, hash));
    rig.record(One, BEAT, 2);
    rig.to(6 * BEAT);
    let layer = rig.layers().remove(0).left;
    let n = layer.len();
    rig.locate(6.0 + 24.0 / BEAT as f64);
    let from = rig.run;
    let wet = rig.to(9 * BEAT);
    let place = |run: u64| (run - BEAT) as usize % n;
    // Round 3 runs from beat 5 to beat 7.
    for (i, s) in wet.iter().enumerate() {
        let run = from + i as u64;
        if run < 7 * BEAT {
            assert!((s - layer[place(run)]).abs() < 1e-6, "{run}");
        } else if run > 7 * BEAT + FADE as u64 {
            assert!((s - layer[place(run + 24)]).abs() < 1e-6, "{run}");
        }
    }
}

#[test]
fn stop_and_play_keep_the_loops_places() {
    let mut rig = Rig::new(on(0, 9 * BEAT, hash));
    // Loop 1 from beat 5, the second beat of bar 2; loop 2 begins 2 later.
    rig.press(Press::Loop(One), 5 * BEAT);
    rig.press(Press::Loop(Two), 7 * BEAT);
    rig.press(Press::Loop(Two), 10 * BEAT);
    rig.to(12 * BEAT);
    let layers = rig.layers();
    let (one, two) = (&layers[0].left, &layers[1].left);
    assert_eq!((one.len(), two.len()), (48_000, 72_000));
    assert_eq!(rig.engine.view(One).offset_beats, 1.0);
    assert_eq!(rig.engine.view(Two).offset_beats, 3.0);
    rig.song_stop();
    rig.to(12 * BEAT + FADE as u64);
    let quiet = rig.to(12 * BEAT + 7_777);
    assert!(quiet.iter().all(|&s| s == 0.0));
    assert_eq!(rig.state(One), LoopState::Stopped);
    assert!(rig.engine.view(One).on);
    // From another bar line, and from the middle of a bar.
    for beats in [32.0, 65.5] {
        rig.song_play(beats);
        let now = rig.run;
        let bar = (now as f64 - (beats % 4.0) * BEAT as f64) as i64;
        rig.to(now + FADE as u64);
        let wet = rig.to(now + 9 * BEAT);
        for (i, s) in wet.iter().enumerate() {
            let t = (now + FADE as u64) as i64 + i as i64 - bar;
            let a = (t - BEAT as i64).rem_euclid(one.len() as i64) as usize;
            let b = (t - 3 * BEAT as i64).rem_euclid(two.len() as i64) as usize;
            assert!((s - one[a] - two[b]).abs() < 1e-6, "{beats}: frame {i}");
        }
        rig.song_stop();
        rig.to(rig.run + 1_234);
    }
}

/// What two stopped loops give when the song plays from its beat `from`, for
/// `frames`, if that Play counts as begun at beat 0 (`counts`).
fn played_from(from: f64, counts: bool, block: usize, frames: u64) -> (Vec<f32>, u64) {
    let mut rig = Rig::stopped(|_| 0.0);
    rig.block = block;
    // At this tempo no beat but the first is on a frame.
    rig.song.bpm = 97.3;
    let free = LoadedLoop {
        len_beats: None,
        offset_beats: 0.377,
        ..loaded(&noise(8, 17_771), 1)
    };
    let beats = noise(9, 3 * BEAT as usize);
    assert!(rig.engine.load(One, loaded(&beats, 3)).is_ok());
    assert!(rig.engine.load(Two, free).is_ok());
    rig.to(1_111);
    let quarter = SR * 60.0 / 97.3;
    let zero = (1_111.0 - from * quarter).round();
    if counts {
        rig.song_play(0.0);
        let at_zero = BlockFacts {
            run: zero as u64,
            ..rig.facts()
        };
        rig.engine.start_from(&at_zero);
    }
    rig.song_play((1_111.0 - zero) / quarter);
    // Its own tempo there is another one.
    rig.song.bpm = if counts && from > 0.0 { 150.0 } else { 97.3 };
    let wet = rig.to(1_111 + frames);
    (wet, zero as u64)
}

#[test]
fn a_play_can_count_as_begun_at_another_place() {
    let whole = played_from(0.0, false, 480, 500_000).0;
    assert_eq!(played_from(0.0, true, 480, 500_000).0, whole);
    for block in [480, 1_024, 77] {
        // Later: from the first frame on where the loops would be by now.
        // (The rig's run frames cannot be before 0, so it is not by much.)
        let (wet, zero) = played_from(0.04, true, block, 300_000);
        let past = (1_111 - zero) as usize;
        assert!(past > 1_000);
        assert_eq!(wet[FADE..], whole[past + FADE..past + 300_000]);
        // Before it: silent until then, however long that is.
        for early in [1.3, 9.0] {
            let (wet, zero) = played_from(-early, true, block, 500_000);
            let ahead = (zero - 1_111) as usize;
            assert!(wet[..ahead].iter().all(|s| *s == 0.0));
            assert_eq!(wet[ahead..], whole[..500_000 - ahead]);
        }
    }
}

#[test]
fn a_song_that_stops_before_the_place_starts_nothing() {
    let mut rig = Rig::stopped(|_| 0.0);
    let new = noise(9, 2 * BEAT as usize);
    assert!(rig.engine.load(One, loaded(&new, 2)).is_ok());
    rig.song_play(-2.0);
    let zero = BlockFacts {
        run: 2 * BEAT,
        beats: 0.0,
        bar_start_beats: 0.0,
        ..rig.facts()
    };
    rig.started = true;
    rig.engine.start_from(&zero);
    rig.to(BEAT);
    rig.song_stop();
    assert!(rig.to(4 * BEAT).iter().all(|s| *s == 0.0));
    assert_eq!(rig.state(One), LoopState::Stopped);
}

#[test]
fn a_loop_made_while_stopped_starts_on_the_bar_at_song_play() {
    let mut rig = Rig::stopped(on(0, 6 * BEAT, hash));
    // It starts at its press, and sets the clock: loop 2 follows it.
    rig.press(Press::Loop(One), 10_001);
    rig.press(Press::Loop(One), 10_001 + 2 * BEAT + 500);
    rig.press(Press::Loop(Two), 10_001 + 3 * BEAT + 900);
    rig.press(Press::Loop(Two), 10_001 + 4 * BEAT - 900);
    rig.to(6 * BEAT);
    let layers = rig.layers();
    assert_eq!(layers[0].left[..1_000], input(10_001, 1_000)[..]);
    let from = 10_001 + 3 * BEAT;
    assert_eq!(layers[1].left[..1_000], input(from, 1_000)[..]);
    assert_eq!(rig.engine.view(One).offset_beats, 0.0);
    assert_eq!(rig.engine.view(Two).offset_beats, 3.0);
    rig.engine.set(Two, false, false, 0.0, 1);
    rig.to(6 * BEAT + 4_321);
    rig.song_play(9.0);
    let now = rig.run;
    rig.to(now + 480);
    let wet = rig.to(now + BEAT);
    // Beat 9 is one beat into its bar.
    let at = BEAT as usize;
    same(&wet, &layers[0].left[at + 480..2 * at], 1e-6);
}

/// A sine with whole cycles in a beat of `beat` frames.
fn sine(beat: f64, cycles: f64) -> impl Fn(u64) -> f32 {
    move |run| {
        let turns = run as f64 * cycles / beat;
        (0.25 * (std::f64::consts::TAU * turns.fract()).sin()) as f32
    }
}

#[test]
fn half_plays_an_octave_down_at_twice_the_length() {
    let mut rig = Rig::new(sine(BEAT as f64, 50.0));
    rig.record(One, BEAT, 2);
    rig.to(3 * BEAT);
    rig.engine.set(One, false, true, 1.0, u16::MAX);
    let wet = rig.to(7 * BEAT);
    let view = rig.engine.view(One);
    assert_eq!((view.len_beats, view.frames), (Some(4), 4 * BEAT));
    // From the top: the first half beat of the recording takes one beat.
    for (i, got) in wet.iter().enumerate().take(BEAT as usize).skip(FADE) {
        let want = 0.25 * (std::f64::consts::TAU * i as f64 / 960.0).sin();
        assert!((f64::from(*got) - want).abs() < 1e-4, "frame {i}");
    }
    let again = rig.to(11 * BEAT);
    same(&again[FADE..], &wet[FADE..], 1e-6);
}

#[test]
fn reverse_is_the_mirror() {
    let mut rig = Rig::new(on(0, 3 * BEAT, hash));
    rig.record(One, BEAT, 2);
    rig.to(5 * BEAT);
    let layer = rig.layers().remove(0).left;
    // Mid-round: the round keeps its start.
    rig.to(6 * BEAT);
    rig.engine.set(One, true, false, 1.0, 1);
    rig.to(6 * BEAT + 480);
    let wet = rig.to(9 * BEAT);
    let mirror: Vec<f32> = layer.iter().rev().copied().collect();
    let at = BEAT as usize + 480;
    let want: Vec<f32> = [&mirror[at..], &mirror[..]].concat();
    assert_eq!(wet, want);
    rig.engine.set(One, false, false, 1.0, 1);
    rig.to(11 * BEAT);
    assert_eq!(rig.to(13 * BEAT), layer);
}

#[test]
fn an_overdub_while_reversed_or_halved_sounds_as_played() {
    for (reverse, half) in [(true, false), (false, true), (true, true)] {
        // A silent first layer; the overdub is heard alone.
        let mut rig = Rig::new(on(4 * BEAT, 20 * BEAT, hash));
        rig.record(One, BEAT, 2);
        rig.to(3 * BEAT);
        rig.engine.set(One, reverse, half, 1.0, u16::MAX);
        let len = if half { 4 * BEAT } else { 2 * BEAT };
        let from = 3 * BEAT + len;
        rig.press(Press::Loop(One), from);
        rig.press(Press::Loop(One), from + len);
        rig.to(from + len + 480);
        rig.input = Box::new(|_| 0.0);
        let wet = rig.to(from + 2 * len);
        let keep = len as usize - 480 - FADE;
        same(&wet[..keep], &input(from + 480, len - 480)[..keep], 1e-6);
        let layer = rig.layers().pop().unwrap();
        assert_eq!(layer.facts.reversed, reverse);
        assert_eq!(layer.facts.speed, if half { 2.0 } else { 1.0 });
        // Both off: it turns with the loop, and doubles in speed.
        rig.engine.set(One, false, false, 1.0, u16::MAX);
        rig.to(from + 2 * len + 2 * BEAT);
        let wet = rig.to(from + 2 * len + 4 * BEAT);
        let n = layer.left.len();
        let step = if half { 2 } else { 1 };
        for i in (0..wet.len()).step_by(7) {
            let k = i * step;
            let k = if reverse { n - 1 - k } else { k };
            assert!((wet[i] - layer.left[k]).abs() < 1e-6, "{i}");
        }
    }
}

#[test]
fn a_layer_made_at_half_sounds_as_played_at_half() {
    // Half is on before the loop is made.
    let mut rig = Rig::new(on(0, 5 * BEAT, hash));
    rig.engine.set(One, false, true, 1.0, 0);
    rig.record(One, BEAT, 4);
    rig.to(9 * BEAT);
    let wet = rig.to(13 * BEAT);
    let layer = rig.layers().remove(0);
    assert_eq!(layer.left.len() as u64, 4 * BEAT);
    assert_eq!((layer.facts.speed, layer.facts.beats), (2.0, Some(2)));
    assert_eq!(wet, layer.left);
    assert_eq!(rig.engine.view(One).len_beats, Some(4));
    rig.engine.set(One, false, false, 1.0, 1);
    rig.to(15 * BEAT);
    let wet = rig.to(17 * BEAT);
    assert_eq!(rig.engine.view(One).len_beats, Some(2));
    let fast: Vec<f32> = layer.left.iter().step_by(2).copied().collect();
    same(&wet, &fast, 1e-6);
}

#[test]
fn turning_a_switch_mid_overdub_keeps_all_that_was_played() {
    let mut rig = Rig::new(on(3 * BEAT, 7 * BEAT, hash));
    rig.record(One, BEAT, 2);
    rig.press(Press::Loop(One), 5 * BEAT);
    rig.to(6 * BEAT);
    rig.engine.set(One, true, false, 1.0, u16::MAX);
    rig.press(Press::Loop(One), 7 * BEAT);
    rig.to(7 * BEAT);
    rig.settle();
    let layers = rig.layers();
    assert_eq!(layers.len(), 3);
    let at = BEAT as usize;
    assert!(!layers[1].facts.reversed && layers[2].facts.reversed);
    assert_eq!(layers[1].left[..at], input(5 * BEAT, BEAT)[..]);
    let end = 2 * at - FADE;
    assert_eq!(layers[2].left[at..end], input(6 * BEAT, BEAT)[..at - FADE]);
}

#[test]
fn another_tempo_keeps_the_recorded_speed() {
    let mut rig = Rig::new(on(0, 3 * BEAT, hash));
    rig.record(One, BEAT, 2);
    rig.to(5 * BEAT);
    rig.song.beats = 5.0;
    rig.song.run = rig.run;
    rig.song.bpm = 97.0;
    let wet = rig.to(9 * BEAT);
    let layer = &rig.layers()[0].left;
    assert_eq!(wet, [&layer[..], &layer[..]].concat());
    assert_eq!(rig.engine.view(One).bpm, 120.0);
    // A jump does not move it either: it is not in step.
    rig.locate(20.3);
    assert_eq!(rig.to(11 * BEAT), *layer);
}

#[test]
fn no_step_at_any_join() {
    // The second tempo gives a beat of 23,166.02 frames, so rounds differ
    // in length by a frame.
    for (bpm, cycles) in [(120.0, 50.0), (124.32, 48.0)] {
        let beat = SR * 60.0 / bpm;
        // Two joins of 1.41 times the level can fall together: the sine is a
        // held sound, so the one at the loop's end takes 100 ms.
        let most = 2.0 * 0.25 * std::f64::consts::TAU * cycles / beat;
        for (what, shift) in [("dry", 0), ("late", 700)] {
            let mut rig = Rig::new(sine(beat, cycles));
            rig.song.bpm = bpm;
            rig.shift = shift;
            let at = |b: f64| (b * beat) as u64;
            let lp = Press::Loop(One);
            let mut wet = Vec::new();
            // Trimmed, then a long run of rounds.
            rig.press(lp, at(1.0) + 900);
            rig.press(lp, at(4.0) + 1_111);
            wet.extend(rig.to(at(20.3)));
            for (reverse, half) in [(true, false), (true, true), (false, true), (false, false)] {
                rig.engine.set(One, reverse, half, 1.0, u16::MAX);
                wet.extend(rig.to(rig.run + 29_333));
                // Twice within one fade.
                rig.engine.set(One, !reverse, half, 1.0, u16::MAX);
                wet.extend(rig.to(rig.run + 100));
                rig.engine.set(One, reverse, half, 0.7, u16::MAX);
                wet.extend(rig.to(rig.run + 9_333));
                rig.engine.set(One, reverse, half, 1.0, u16::MAX);
            }
            for stop_at in [StopAt::Now, StopAt::LoopEnd, StopAt::Fade] {
                rig.engine.set_options(Options {
                    stop_at,
                    ..options()
                });
                rig.press(Press::Stop, rig.run + 13_579);
                wet.extend(rig.to(rig.run + 5 * BEAT));
                assert_eq!(rig.state(One), LoopState::Stopped);
                rig.press(lp, rig.run + 1_357);
                wet.extend(rig.to(rig.run + 3 * BEAT));
                // Taken back in mid-ending.
                rig.press(Press::Stop, rig.run + 400);
                rig.press(lp, rig.run + 3_000);
                wet.extend(rig.to(rig.run + 3 * BEAT));
                assert_eq!(rig.state(One), LoopState::Playing);
            }
            // An overdub, undone and brought back, while it wraps.
            rig.press(lp, rig.run + 10_000);
            rig.press(lp, rig.run + 100_000);
            wet.extend(rig.to(rig.run + 200_000));
            let shown = rig.engine.view(One).shown;
            assert!(shown >= 2);
            rig.engine.set(One, false, false, 1.0, 1);
            wet.extend(rig.to(rig.run + 5_000));
            let undone = wet.len();
            rig.locate(50.3);
            wet.extend(rig.to(rig.run + 5_000));
            rig.song_stop();
            wet.extend(rig.to(rig.run + 5_000));
            rig.song_play(11.7);
            wet.extend(rig.to(rig.run + 90_000));
            rig.press(Press::Clear(One), rig.run + 300);
            wet.extend(rig.to(rig.run + 5_000));
            assert_eq!(wet.last(), Some(&0.0));
            assert!(undone > 0);
            for (i, w) in wet.windows(2).enumerate() {
                let step = f64::from((w[1] - w[0]).abs());
                // Layers of the same sine add up.
                let most = if i < undone && i + 5_300 > undone - 200_000 {
                    f64::from(shown) * most
                } else {
                    most
                };
                assert!(step <= most, "{bpm} {what}: {step} > {most} at {i}");
            }
        }
    }
}

#[test]
fn the_dry_sound_is_untouched() {
    let mut engine = LoopEngine::new(SR);
    let mut host = Rig::new(|_| 0.0).host;
    let mut rig = Rig::new(|_| 0.0);
    let mut dry = noise(5, 512);
    dry[7] = -0.0;
    dry[8] = f32::MIN_POSITIVE / 4.0;
    let (mut l, mut r) = (dry.clone(), dry.clone());
    engine.process(&mut l, &mut r, &rig.facts(), &mut host);
    let bits = |v: &[f32]| v.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&l), bits(&dry));
    assert_eq!(bits(&r), bits(&dry));
    assert!(host.out.is_empty() && host.taken == 0);
}

#[test]
fn out_of_chunks_ends_the_recording_and_says_full() {
    let full = |rig: &Rig| {
        let full = |o: &&Out| matches!(o, Out::Full(One));
        rig.host.out.iter().filter(full).count()
    };
    // Two chunks are kept back for the end. 9 chunks hold 6.1 beats.
    let mut rig = Rig::new(hash);
    rig.host.chunks = 11;
    rig.press(Press::Loop(One), BEAT);
    rig.to(9 * BEAT);
    assert_eq!(rig.state(One), LoopState::Playing);
    assert_eq!(full(&rig), 1);
    let layer = &rig.layers()[0].left;
    assert_eq!(layer.len() as u64, 6 * BEAT);
    let keep = layer.len() - FADE;
    assert_eq!(layer[..keep], input(BEAT, 6 * BEAT)[..keep]);

    // Not one bar fits: a bar with silence after what was played.
    let mut rig = Rig::new(hash);
    rig.engine.set_length(
        One,
        LengthSpec {
            unit: Unit::Bars,
            count: 0,
        },
    );
    rig.host.chunks = 4;
    rig.press(Press::Loop(One), 4 * BEAT);
    rig.to(8 * BEAT);
    rig.settle();
    let layer = &rig.layers()[0].left;
    assert_eq!(layer.len() as u64, 4 * BEAT);
    let end = 2 * CHUNK_FRAMES;
    assert_eq!(
        layer[..end - FADE],
        input(4 * BEAT, 2 * 16_384)[..end - FADE]
    );
    assert!(layer[end - 1].abs() < 0.01);
    assert!(layer[end..layer.len() - FADE].iter().all(|&s| s == 0.0));

    // An overdub is kept as far as it went.
    let mut rig = Rig::new(hash);
    rig.host.chunks = 3 + 3;
    rig.record(One, BEAT, 2);
    rig.press(Press::Loop(One), 5 * BEAT);
    rig.to(8 * BEAT);
    rig.settle();
    assert_eq!(rig.state(One), LoopState::Playing);
    assert_eq!(full(&rig), 1);
    let layers = rig.layers();
    assert_eq!(layers.len(), 2);
    let keep = CHUNK_FRAMES - FADE;
    assert_eq!(layers[1].left[..keep], input(5 * BEAT, 16_384)[..keep]);

    // Nothing at all to give.
    let mut rig = Rig::new(hash);
    rig.host.chunks = 0;
    rig.press(Press::Loop(One), BEAT);
    rig.to(2 * BEAT);
    assert_eq!((rig.state(One), full(&rig)), (LoopState::Empty, 1));
}

#[test]
fn the_same_presses_give_the_same_samples_at_every_block_size() {
    for (shift, bpm) in [(0, 120.0), (700, 124.32)] {
        let made = |block: usize| {
            let mut rig = Rig::new(hash);
            rig.block = block;
            rig.shift = shift;
            rig.song.bpm = bpm;
            let (one, two) = (Press::Loop(One), Press::Loop(Two));
            rig.engine.set_options(Options {
                stop_at: StopAt::LoopEnd,
                ..options()
            });
            let mut at = 0;
            for (gap, press) in [
                (23_111, one),
                (70_003, one),
                (30_011, one),
                (60_013, two),
                (50_021, two),
                (3_001, two),
                (40_039, one),
                (60_101, Press::Stop),
                (3_333, one),
                (90_007, two),
                (20_011, Press::Clear(One)),
                (100, one),
                (60_000, Press::Stop),
            ] {
                at += gap;
                rig.press(press, at);
            }
            let wet = rig.to(4_096 * 170);
            (wet, rig.layers())
        };
        let (wet, layers) = made(480);
        assert!(layers.len() >= 6, "{}", layers.len());
        for block in [1, 17, 64, 4_096] {
            let (w, l) = made(block);
            let first = w.iter().zip(&wet).position(|(a, b)| a != b);
            assert_eq!(first, None, "block {block}, shift {shift}");
            assert!(l == layers, "layers at block {block}, shift {shift}");
        }
    }
}

#[test]
fn a_skipped_block_is_a_gap_not_a_drift() {
    let mut rig = Rig::new(on(0, 3 * BEAT, hash));
    rig.record(One, BEAT, 2);
    rig.to(5 * BEAT);
    let layer = rig.layers().remove(0).left;
    let from = rig.run;
    rig.to(from + 4_800);
    rig.run += 512;
    let wet = rig.to(7 * BEAT);
    assert_eq!(wet[..], layer[4_800 + 512..]);

    // While recording, the gap is silence and the rest is in its place.
    let mut rig = Rig::new(hash);
    rig.record(One, BEAT, 2);
    rig.to(2 * BEAT);
    rig.run += 512;
    rig.to(3 * BEAT);
    rig.settle();
    let left = &rig.layers()[0].left;
    let at = BEAT as usize;
    assert_eq!(left[..at], input(BEAT, BEAT)[..]);
    assert!(left[at..at + 512].iter().all(|&s| s == 0.0));
    assert_eq!(
        left[at + 512..2 * at - FADE],
        input(2 * BEAT + 512, BEAT)[..at - 512 - FADE]
    );
}

#[test]
fn a_long_gap_ends_the_recording_and_keeps_it() {
    let mut rig = Rig::new(hash);
    rig.record(One, BEAT, 2);
    rig.press(Press::Loop(One), 4 * BEAT);
    rig.to(4 * BEAT + 9_600);
    rig.run += 1 << 40;
    rig.to(rig.run + 480);
    assert_eq!(rig.state(One), LoopState::Playing);
    rig.settle();
    let layers = rig.layers();
    assert_eq!(layers.len(), 2);
    let at = BEAT as usize;
    assert_eq!(layers[1].left[at..at + 9_600], input(4 * BEAT, 9_600)[..]);

    let mut rig = Rig::new(hash);
    rig.press(Press::Loop(One), BEAT);
    rig.to(3 * BEAT + 960);
    // The device's count starts again from 0.
    rig.run = 0;
    rig.to(BEAT);
    assert_eq!(rig.state(One), LoopState::Recording);
    rig.run += 1 << 40;
    rig.settle();
    assert_eq!(rig.state(One), LoopState::Playing);
    let left = &rig.layers()[0].left;
    assert_eq!(left.len() as u64, 3 * BEAT);
    assert_eq!(left[..2 * at], input(BEAT, 2 * BEAT)[..]);
}

#[test]
fn late_input_lands_on_the_beat() {
    let made = |shift: u64| {
        let mut rig = Rig::new(move |run| hash(run.wrapping_sub(shift)));
        rig.shift = shift as i64;
        rig.press(Press::Loop(One), BEAT);
        rig.press(Press::Loop(One), 3 * BEAT);
        rig.press(Press::Loop(One), 4 * BEAT);
        rig.press(Press::Loop(One), 6 * BEAT);
        rig.to(3 * BEAT);
        let wet = rig.to(6 * BEAT);
        rig.settle();
        (rig.layers(), wet)
    };
    let (want, _) = made(0);
    assert_eq!(want.len(), 3);
    let (got, wet) = made(700);
    same_layers(&got, &want, "shifted");
    // It sounds from the wrap on, though its end was not yet in.
    let first = &got[0].left;
    same(&wet[FADE..2 * BEAT as usize], &first[FADE..], 1e-6);
}

#[test]
fn an_overdub_late_in_a_long_loop_takes_few_chunks() {
    let mut rig = Rig::new(hash);
    // 40 beats are 58.6 chunks.
    rig.record(One, 0, 40);
    rig.to(41 * BEAT);
    let before = rig.host.taken;
    rig.press(Press::Loop(One), 79 * BEAT);
    rig.press(Press::Loop(One), 79 * BEAT + 12_000);
    rig.to(80 * BEAT);
    rig.settle();
    assert!(rig.host.taken - before <= 3, "{}", rig.host.taken - before);
    let layer = &rig.layers()[1].left;
    let at = 39 * BEAT as usize;
    assert!(layer[..at - FADE].iter().all(|&s| s == 0.0));
    assert_eq!(layer[at..at + 12_000], input(79 * BEAT, 12_000)[..]);
}

fn loaded(samples: &[f32], beats: u32) -> LoadedLoop {
    let mut layers: Box<[Option<LoadedLayer>]> = (0..MAX_LAYERS).map(|_| None).collect();
    layers[0] = Some(LoadedLayer {
        audio: LayerAudio::from_samples(samples, samples),
        speed: 1.0,
        reversed: false,
    });
    LoadedLoop {
        layers,
        len_beats: Some(beats),
        frames_exact: samples.len() as f64,
        bpm: 120.0,
        offset_beats: 1.0,
        on: true,
    }
}

#[test]
fn loading_keeps_the_place_and_gives_back_the_old() {
    let mut rig = Rig::new(on(0, 3 * BEAT, hash));
    rig.record(One, BEAT, 2);
    rig.to(6 * BEAT);
    let old = rig.layers().remove(0).left;
    let new = noise(9, 2 * BEAT as usize);
    let back = rig
        .engine
        .load(One, loaded(&new, 2))
        .ok()
        .expect("the old one");
    assert_eq!(back.len_beats, Some(2));
    let layer = back.layers[0].as_ref().expect("its layer");
    assert_eq!(layer.audio.read(1_000), (old[1_000], old[1_000]));
    rig.to(6 * BEAT + 480);
    assert_eq!(rig.state(One), LoopState::Playing);
    assert_eq!(rig.to(7 * BEAT), new[BEAT as usize + 480..]);

    // Into an empty loop: stopped, and Song Play starts it in its place.
    assert!(rig.engine.load(Two, loaded(&new, 2)).is_ok());
    assert_eq!(rig.state(Two), LoopState::Stopped);
    rig.press(Press::Clear(One), rig.run);
    rig.to(8 * BEAT);
    rig.song_play(1.0);
    rig.to(8 * BEAT + 480);
    assert_eq!(rig.to(10 * BEAT), new[480..]);

    // A load in the middle of a take drops the take.
    rig.press(Press::Loop(One), 11 * BEAT);
    rig.to(12 * BEAT);
    assert!(rig.engine.load(One, loaded(&new, 2)).is_ok());
    assert_eq!(rig.state(One), LoopState::Stopped);
    rig.settle();
    assert_eq!(rig.layers().len(), 1);

    // What cannot be played comes straight back.
    let mut bad = loaded(&new, 2);
    bad.frames_exact = f64::NAN;
    let back = rig.engine.load(One, bad).err().expect("refused");
    assert!(back.frames_exact.is_nan());
}

#[test]
fn a_loop_cleared_or_replaced_at_once_is_still_handed_out() {
    for clear in [true, false] {
        let mut rig = Rig::new(hash);
        rig.record(One, BEAT, 2);
        // Too soon for the layer to have been sent.
        rig.to(3 * BEAT + 960);
        assert!(rig.layers().is_empty());
        rig.host.refuse = true;
        let had = rig.host.out.len();
        if clear {
            rig.press(Press::Clear(One), rig.run);
        } else {
            let new = noise(9, 2 * BEAT as usize);
            assert!(rig.engine.load(One, loaded(&new, 2)).is_ok());
        }
        rig.to(4 * BEAT);
        assert_eq!(rig.host.out.len(), had);
        rig.host.refuse = false;
        rig.to(4 * BEAT + 480);
        let left = &rig.layers()[0].left;
        assert_eq!(left[..BEAT as usize], input(BEAT, BEAT)[..]);
        assert!(rig.host.out.iter().any(|o| matches!(o, Out::Retired(_))));
    }
}

/// Whether loop 1 has a layer that the host was not told of, block by block
/// until run frame `to`; and the run frame at which that last changed.
fn unannounced_until(rig: &mut Rig, to: u64) -> (bool, u64) {
    let mut last = (rig.engine.unannounced(One), rig.run);
    while rig.run < to {
        rig.to(rig.run + 480);
        let now = rig.engine.unannounced(One);
        if now != last.0 {
            last = (now, rig.run);
        }
        assert!(!rig.engine.unannounced(Two));
    }
    last
}

#[test]
fn the_engine_says_when_a_layer_is_still_to_be_announced() {
    for shift in [0, 9_600] {
        let mut rig = Rig::new(hash);
        rig.shift = shift;
        rig.record(One, BEAT, 2);
        // Nothing is finished while it records.
        assert_eq!(unannounced_until(&mut rig, 3 * BEAT - 480), (false, 0));
        // From its end until the host is told.
        assert!(unannounced_until(&mut rig, 3 * BEAT + 480).0);
        while rig.layers().is_empty() {
            assert!(rig.engine.unannounced(One), "at {}", rig.run);
            rig.to(rig.run + 480);
        }
        assert!(!rig.engine.unannounced(One));
        // An overdub: from the end of its first round, however long it goes
        // on, until the last is told.
        rig.to(5 * BEAT - 480);
        rig.press(Press::Loop(One), 5 * BEAT);
        assert!(!unannounced_until(&mut rig, 7 * BEAT - 480).0);
        rig.press(Press::Loop(One), 8 * BEAT);
        assert!(unannounced_until(&mut rig, 8 * BEAT + 480).0);
        while rig.layers().len() < 3 {
            assert!(rig.engine.unannounced(One) || rig.layers().len() == 2);
            rig.to(rig.run + 480);
        }
        assert!(!rig.engine.unannounced(One));
    }
}

#[test]
fn a_layer_on_its_way_out_is_still_unannounced() {
    let mut rig = Rig::new(hash);
    rig.record(One, BEAT, 2);
    rig.to(3 * BEAT + 960);
    rig.host.refuse = true;
    rig.press(Press::Clear(One), rig.run);
    rig.to(5 * BEAT);
    assert_eq!(rig.engine.view(One).layers, 0);
    assert!(rig.engine.unannounced(One));
    rig.host.refuse = false;
    rig.to(5 * BEAT + 480);
    assert_eq!(rig.layers().len(), 1);
    assert!(!rig.engine.unannounced(One));
}

#[test]
fn resuming_plays_a_stopped_loop_and_never_records() {
    // Empty: nothing.
    let mut rig = Rig::new(hash);
    rig.engine.resume(One, 100);
    rig.to(BEAT);
    assert_eq!(rig.state(One), LoopState::Empty);
    // Nor later, when it has a layer: that was for one block.
    let new = noise(9, 2 * BEAT as usize);
    assert!(rig.engine.load(One, loaded(&new, 2)).is_ok());
    rig.to(BEAT + 480);
    assert_eq!(rig.state(One), LoopState::Stopped);
    // Emptied between the call and the block.
    rig.engine.resume(One, 100);
    let none = LoadedLoop {
        layers: Box::default(),
        len_beats: None,
        frames_exact: 0.0,
        bpm: 0.0,
        offset_beats: 0.0,
        on: false,
    };
    assert!(rig.engine.load(One, none).is_ok());
    rig.to(2 * BEAT);
    assert_eq!(rig.state(One), LoopState::Empty);
    // Stopped: it plays from where it was. Its round began on beat 1.
    assert!(rig.engine.load(One, loaded(&new, 2)).is_ok());
    rig.engine.resume(One, BEAT);
    let wet = rig.to(5 * BEAT);
    assert_eq!(rig.state(One), LoopState::Playing);
    assert!(rig.engine.view(One).on);
    // As a loop that was pressed on beat 1 and never stopped.
    let n = BEAT as usize;
    same(&wet[n + 480..3 * n - 480], &new[480..2 * n - 480], 1e-6);
    // Playing: no overdub.
    rig.engine.resume(One, 100);
    rig.to(6 * BEAT);
    assert_eq!(rig.state(One), LoopState::Playing);
}

#[test]
fn waiting_presses_can_be_taken_out_in_order() {
    let mut rig = Rig::new(hash);
    rig.to(BEAT);
    for (press, run) in [
        (Press::Loop(Two), BEAT + 9_000),
        (Press::Stop, BEAT + 3_000),
        (Press::Loop(One), BEAT + 6_000),
    ] {
        rig.engine.press(TimedPress {
            press,
            run,
            source: LoopSource::LiveAudio,
        });
    }
    let mut taken = Vec::new();
    while let Some(p) = rig.engine.take_press() {
        taken.push(p);
    }
    let want = [Press::Stop, Press::Loop(One), Press::Loop(Two)];
    assert_eq!(taken, want);
    rig.to(2 * BEAT);
    assert_eq!(rig.state(One), LoopState::Empty);
    assert_eq!(rig.state(Two), LoopState::Empty);
}

#[test]
fn both_loops_full_of_layers() {
    let mut rig = Rig::at_rate(8_000.0, hash);
    rig.engine.set_length(One, FREE);
    rig.engine.set_length(Two, FREE);
    for (id, from) in [(One, 1_000), (Two, 3_000)] {
        rig.press(Press::Loop(id), from);
        rig.press(Press::Loop(id), from + 500);
        rig.press(Press::Loop(id), from + 1_000);
    }
    rig.to(150 * 500);
    for id in [One, Two] {
        assert_eq!(rig.state(id), LoopState::Playing);
        assert_eq!(usize::from(rig.engine.view(id).layers), MAX_LAYERS);
    }
    let full = |o: &&Out| matches!(o, Out::Full(_));
    assert_eq!(rig.host.out.iter().filter(full).count(), 2);
    rig.press(Press::ClearAll, rig.run);
    rig.settle();
    assert_eq!(rig.layers().len(), 2 * MAX_LAYERS);
    let retired = |o: &&Out| matches!(o, Out::Retired(_));
    assert_eq!(rig.host.out.iter().filter(retired).count(), 2 * MAX_LAYERS);
}

#[test]
fn hostile_facts_give_finite_output() {
    let odd = [f64::NAN, 0.0, -1.0, f64::INFINITY, 1e300, 1e-300];
    let mut host = Rig::new(|_| 0.0).host;
    for rate in [48_000.0, f64::NAN, 0.0, -5.0, 1.0] {
        let mut engine = LoopEngine::new(rate);
        let mut run = 0u64;
        for i in 0..600usize {
            let v = |k: usize| odd[(i / 7 * (k + 3) + k) % odd.len()];
            let id = if i % 3 == 0 { One } else { Two };
            engine.set_length(
                id,
                LengthSpec {
                    unit: [Unit::Bars, Unit::Beats, Unit::Free][i % 3],
                    count: [0, 1, u16::MAX][i / 5 % 3],
                },
            );
            let press = [
                Press::Loop(One),
                Press::Loop(Two),
                Press::Stop,
                Press::Loop(One),
                Press::SongPlay,
                Press::Loop(Two),
                Press::ClearAll,
            ][i / 11 % 7];
            let at = [run, 0, u64::MAX, run.wrapping_add(100)][i % 4];
            engine.press(TimedPress {
                press,
                run: at,
                source: LoopSource::LiveAudio,
            });
            let level = [1.0, f32::NAN, f32::MAX, -1.0][i % 4];
            engine.set(id, i % 5 == 0, i % 7 == 0, level, i as u16);
            let mut l = vec![[0.5, f32::NAN, f32::MAX, f32::INFINITY][i % 4]; 300];
            let mut r = vec![-0.25; 299];
            let facts = BlockFacts {
                run,
                playing: i % 9 < 5,
                beats: v(0),
                bar_start_beats: v(1),
                grid: Grid {
                    bpm: if i % 2 == 0 { 120.0 } else { v(2) },
                    sample_rate: if i % 3 == 0 { v(3) } else { 48_000.0 },
                    quarters_per_beat: if i % 5 == 0 { v(4) } else { 1.0 },
                    beats_per_bar: (i % 5) as u16,
                },
                jumped: i % 4 == 0,
                song_started: i % 13 == 0,
                song_stopped: i % 17 == 0,
                shift: both([0, i64::MAX, i64::MIN, 700][i / 3 % 4]),
                arrival: [0, 0, 512, u64::MAX][i / 7 % 4],
            };
            engine.process(&mut l, &mut r, &facts, &mut host);
            assert!(l.iter().take(299).chain(&r).all(|s| s.is_finite()), "{i}");
            for id in [One, Two] {
                let view = engine.view(id);
                assert!((0.0..=1.0).contains(&view.position), "{view:?}");
                assert!(view.offset_beats.is_finite() && view.bpm.is_finite());
            }
            run = match i % 50 {
                48 => u64::MAX - 5,
                49 => 3,
                _ => run.wrapping_add(300),
            };
        }
        host.out.clear();
    }
}

/// Says where two sets of layers differ.
#[track_caller]
fn same_layers(got: &[Got], want: &[Got], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: layers");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert_eq!((g.id, g.facts), (w.id, w.facts), "{what}: layer {i}");
        assert_eq!(g.left.len(), w.left.len(), "{what}: layer {i}");
        for (side, g, w) in [("left", &g.left, &w.left), ("right", &g.right, &w.right)] {
            let first = g.iter().zip(w).position(|(a, b)| a != b);
            assert_eq!(first, None, "{what}: layer {i}, {side}");
        }
    }
}

/// Numbers in no order, the same for the same seed.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(1);
        (steady(self.0.wrapping_mul(0x1_0001)).to_bits() as u64 >> 2) % n
    }
}

/// Everything at once, at places nobody would choose: presses, some 10 to 40
/// ms apart, some just before or after the song starts, stops or jumps;
/// switches, layers undone, a shift that changes. If `late`, presses come in
/// late, there may be little memory, and blocks may stay away for more than
/// a second. Returns what the loops added, and the most layers that sounded.
fn any_playing(
    seed: u64,
    block: usize,
    late: bool,
    sound: Box<dyn Fn(u64) -> f32>,
) -> (Vec<f32>, usize, Rig) {
    const STEP: u64 = 4_096;
    let mut dice = Dice(seed << 20);
    let mut rig = Rig::new(sound);
    rig.block = block;
    rig.shift = [0, 0, 700, 9_000][dice.below(4) as usize];
    rig.song.bpm = [120.0, 124.32, 171.3][dice.below(3) as usize];
    let units = [Unit::Beats, Unit::Beats, Unit::Bars, Unit::Free];
    for id in [One, Two] {
        let unit = units[dice.below(4) as usize];
        let count = dice.below(3) as u16;
        rig.engine.set_length(id, LengthSpec { unit, count });
    }
    if late && dice.below(3) == 0 {
        rig.host.chunks = 8 + dice.below(60) as usize;
    }
    let (mut wet, mut most) = (Vec::new(), 0);
    // The run frames left out so far; what happened that may begin a
    // recording; and the times the memory was full by the last of them.
    let (mut left_out, mut begun, mut full_by) = (0, 0, 0);
    for step in 0..220 {
        if late && dice.below(100) == 0 {
            // Where the sine is 0, before it and after: the hole it leaves in
            // the input is no step of the looper's.
            wet.extend(rig.to(rig.run.next_multiple_of(480)));
            let gap = 480 * (101 + dice.below(120));
            rig.run += gap;
            left_out += gap;
            // What sounds jumps there.
            wet.push(f32::NAN);
        }
        let from = step * STEP + left_out;
        let (had, before) = (rig.due.len(), begun);
        let id = if dice.below(2) == 0 { One } else { Two };
        if dice.below(100) < 35 {
            let press = match dice.below(20) {
                0..=14 => Press::Loop(id),
                15..=17 => Press::Stop,
                18 => Press::Clear(id),
                _ => Press::ClearAll,
            };
            let by = if late { dice.below(6_000) } else { 0 };
            let at = from + dice.below(STEP);
            rig.press_late(press, at, by);
            if dice.below(4) == 0 {
                // Again, as a pedal bounces or a foot stutters.
                rig.press_late(press, at + 480 + dice.below(1_440), by);
            }
        }
        if dice.below(60) == 0 {
            rig.shift = [0, 700, 9_600, 30_000][dice.below(4) as usize];
        }
        let shown = rig.engine.view(id).shown;
        let what = dice.below(60);
        if (8..=10).contains(&what) && dice.below(2) == 0 {
            // A press around the song's own event, on either side of it.
            let at = (from + dice.below(960)).saturating_sub(480);
            let by = if late { dice.below(2_000) } else { 0 };
            rig.press_late(Press::Loop(id), at, by);
        }
        begun += rig.due.len() - had + usize::from(what <= 10);
        match what {
            0 | 1 => rig.engine.set(id, true, false, 1.0, shown),
            2 => rig.engine.set(id, false, true, 1.0, shown),
            3 => rig.engine.set(id, true, true, 0.5, shown),
            4 | 5 => rig.engine.set(id, false, false, 1.0, shown),
            6 => rig.engine.set(id, false, false, 1.0, 1),
            7 => rig.engine.set(id, false, false, 1.0, u16::MAX),
            8 => rig.locate(dice.below(1_000) as f64 / 7.0),
            9 if rig.song.playing => rig.song_stop(),
            10 if !rig.song.playing => rig.song_play(dice.below(200) as f64 / 3.0),
            11 | 12 => rig.engine.set_options(Options {
                take_turns: dice.below(2) == 0,
                stop_at: [StopAt::Now, StopAt::LoopEnd, StopAt::Fade][dice.below(3) as usize],
                with_song: dice.below(4) > 0,
            }),
            _ => {}
        }
        wet.extend(rig.to(from + STEP));
        // Once for each recording. A loop has up to 4 not all in yet.
        if begun != before || !rig.due.is_empty() {
            full_by = fulls(&rig);
        }
        assert!(
            fulls(&rig) <= full_by + 8,
            "seed {seed}: full again and again"
        );
        assert!(fulls(&rig) <= begun, "seed {seed}: full too often");
        let shown = |id| usize::from(rig.engine.view(id).shown) + 1;
        most = most.max(shown(One) + shown(Two));
    }
    (wet, most, rig)
}

#[test]
fn any_playing_is_the_same_at_every_block_size() {
    // The last ones failed once.
    for seed in (0..50).chain([343, 606, 1149, 1992, 2042]) {
        // Clear hands out all that is finished, and drops the rest.
        let clear = |rig: &mut Rig| {
            rig.press(Press::ClearAll, rig.run + 2_000);
            rig.settle();
        };
        let sound = if seed % 2 == 0 { hash } else { steady };
        let (want, _, mut rig) = any_playing(seed, 4_096, false, Box::new(sound));
        clear(&mut rig);
        for block in [512, 77] {
            let (got, _, mut other) = any_playing(seed, block, false, Box::new(sound));
            clear(&mut other);
            // The two loops' layers may be sent in another order.
            let of_each = |rig: &Rig| {
                let mut layers = rig.layers();
                layers.sort_by_key(|l| l.id == Two);
                layers
            };
            let first = got.iter().zip(&want).position(|(a, b)| a != b);
            assert_eq!(first, None, "seed {seed}, block {block}");
            same_layers(&of_each(&other), &of_each(&rig), &format!("seed {seed}"));
        }
    }
}

#[test]
fn any_playing_has_no_step_and_loses_no_memory() {
    // The last ones failed once.
    for seed in (0..140).chain([5469, 6651]) {
        let late = seed % 2 == 0;
        let (wet, most, mut rig) = any_playing(seed, 512, late, Box::new(sine(BEAT as f64, 50.0)));
        // A layer made with Half on moves twice as fast with Half off.
        let step = 2.0 * 1.5 * 0.25 * std::f64::consts::TAU / 480.0 * most as f64;
        for (i, w) in wet.windows(2).enumerate() {
            let got = f64::from((w[1] - w[0]).abs());
            assert!(
                got <= step || got.is_nan(),
                "seed {seed}: {got} > {step} at {i}"
            );
        }
        // Every layer the host gave comes back, and at most once.
        rig.settle();
        rig.press(Press::ClearAll, rig.run + 2_000);
        rig.settle();
        let retired = |o: &&Out| matches!(o, Out::Retired(_));
        let retired = rig.host.out.iter().filter(retired).count();
        assert_eq!(retired, rig.host.given, "seed {seed}");
    }
}

#[test]
fn presses_that_come_late_give_the_same_layers() {
    for seed in 0..60 {
        let made = |late: u64| {
            let mut dice = Dice(seed << 20);
            let mut rig = Rig::new(if seed % 2 == 0 { hash } else { steady });
            rig.shift = [0, 700][dice.below(2) as usize];
            rig.song.bpm = [120.0, 124.32][dice.below(2) as usize];
            let units = [Unit::Beats, Unit::Beats, Unit::Free];
            for id in [One, Two] {
                let unit = units[dice.below(3) as usize];
                let count = 2 * dice.below(2) as u16;
                rig.engine.set_length(id, LengthSpec { unit, count });
            }
            let mut at = 0;
            for _ in 0..25 {
                at += 9_000 + dice.below(60_000);
                let id = if dice.below(4) == 0 { Two } else { One };
                let press = match dice.below(12) {
                    0 => Press::Stop,
                    // One more on time: a late Clear may find a round whole
                    // that it would have cut short.
                    1 => {
                        rig.press(Press::Clear(id), at + 8_000);
                        continue;
                    }
                    _ => Press::Loop(id),
                };
                rig.press_late(press, at, late);
                let more = dice.below(12);
                if more < 3 {
                    // Again, 10 to 40 ms later: a bounce.
                    rig.press_late(press, at + 480 + dice.below(1_440), late);
                }
                if more == 3 {
                    // All is in by then; the next take has another shift.
                    rig.to(at + 8_500);
                    rig.shift = [0, 700, 9_600][dice.below(3) as usize];
                }
            }
            rig.to(at + 4_096);
            rig.press(Press::Stop, at + 30_000);
            rig.settle();
            rig.settle();
            let mut layers = rig.layers();
            layers.sort_by_key(|l| l.id == Two);
            // By the time a late press comes the other loop may have ended;
            // the distance is then counted from another bar line.
            for layer in &mut layers {
                layer.facts.offset_beats = 0.0;
            }
            layers
        };
        let want = made(0);
        for late in [1, 480, 4_096] {
            same_layers(&made(late), &want, &format!("seed {seed}, {late} late"));
        }
    }
}

/// The song starts, stops or jumps just after a press that comes in after
/// it. The press meets the loop as it is by then, so it may do something
/// else than on time; but where nothing was recorded or played before it,
/// all is the same, and the loop is on the song's beat.
#[test]
fn a_first_press_around_the_songs_own_events_may_come_late() {
    for seed in 0..60 {
        let made = |late: u64| {
            let mut dice = Dice(seed << 20 | 7);
            let mut rig = Rig::new(if seed % 2 == 0 { hash } else { steady });
            rig.block = 96;
            rig.song.playing = dice.below(3) == 0;
            rig.song.bpm = [120.0, 124.32][dice.below(2) as usize];
            rig.shift = [0, 700][dice.below(2) as usize];
            let event = 40_032;
            let unit = [Unit::Beats, Unit::Free][dice.below(2) as usize];
            let count = 2 * dice.below(2) as u16;
            rig.engine.set_length(One, LengthSpec { unit, count });
            let press = event - 1 - dice.below(1_900);
            rig.press_late(Press::Loop(One), press, late);
            let end = event + 30_000 + dice.below(90_000);
            rig.press(Press::Loop(One), end);
            rig.press(Press::Loop(One), end + 30_000);
            rig.press(Press::Loop(One), end + 90_000);
            rig.to(event);
            let to = dice.below(1_000) as f64 / 7.0;
            match (rig.song.playing, dice.below(2)) {
                (false, _) => rig.song_play(to),
                (true, 0) => rig.song_stop(),
                (true, _) => rig.locate(to),
            }
            rig.to(event + 200_016);
            let wet = rig.to(event + 300_000);
            rig.settle();
            (rig.layers(), wet)
        };
        let (want, wet) = made(0);
        for late in [500, 2_000, 4_096] {
            let (layers, w) = made(late);
            let what = format!("seed {seed}, {late} late");
            same_layers(&layers, &want, &what);
            let first = w.iter().zip(&wet).position(|(a, b)| (a - b).abs() > 1e-5);
            assert_eq!(first, None, "{what}");
        }
    }
}

#[test]
fn a_late_press_on_a_finishing_loop_is_ignored_when_it_has_ended() {
    let mut rig = Rig::new(hash);
    // Stop at 1.6 beats: it records on to the second beat, then is silent.
    rig.press(Press::Loop(One), BEAT);
    rig.press(Press::Stop, BEAT * 26 / 10);
    // Pressed before that end, heard after it.
    rig.press_late(Press::Loop(One), 3 * BEAT - 1_000, 4_096);
    rig.to(4 * BEAT);
    assert_eq!(rig.state(One), LoopState::Stopped);
    assert_eq!(rig.engine.view(One).frames, 2 * BEAT);
}

#[test]
fn a_loop_cleared_with_layers_undone_hands_them_out_in_order() {
    let mut rig = Rig::new(hash);
    rig.record(One, BEAT, 1);
    rig.to(2 * BEAT + 100);
    rig.press(Press::Loop(One), 2 * BEAT + 2_100);
    rig.press(Press::Loop(One), 3 * BEAT - 1_000);
    rig.to(3 * BEAT + 100);
    assert_eq!(rig.engine.view(One).layers, 2);
    // Within one block: the overdub is undone and replaced, then all goes.
    rig.engine.set(One, false, false, 1.0, 1);
    rig.press(Press::Loop(One), 3 * BEAT + 2_100);
    rig.press(Press::Loop(One), 3 * BEAT + 4_200);
    rig.press(Press::Clear(One), 4 * BEAT + 1_000);
    rig.block = 2 * BEAT as usize;
    rig.settle();
    let first: Vec<bool> = rig.layers().iter().map(|l| l.facts.first).collect();
    assert_eq!(first, [true, false, false]);
}

#[test]
fn a_late_close_does_not_cut_a_layer_that_sounds() {
    // A loop of 45 ms: its overdub sounds again before all of it is in.
    let mut rig = Rig::new(sine(BEAT as f64, 50.0));
    rig.shift = 700;
    rig.engine.set_length(One, FREE);
    rig.press(Press::Loop(One), BEAT);
    rig.press(Press::Loop(One), BEAT + 2_157);
    let open = BEAT + 5 * 2_157 + 900;
    let close = BEAT + 8 * 2_157 + 40;
    rig.press(Press::Loop(One), open);
    rig.press_late(Press::Loop(One), close, 2_640);
    let wet = rig.to(3 * BEAT);
    assert_eq!(rig.state(One), LoopState::Playing);
    // Five layers at most, each no steeper than 1.5 times the sine.
    let step = 5.0 * 1.5 * 0.25 * std::f64::consts::TAU / 480.0;
    let from = (close + 2_000) as usize;
    for (i, w) in wet.windows(2).enumerate().skip(from).take(2_000) {
        let got = f64::from((w[1] - w[0]).abs());
        assert!(got <= step, "{got} > {step} at {i}");
    }
}

#[test]
fn a_late_press_on_the_other_loop_means_the_end_too() {
    let opened = |late: u64| {
        let mut rig = Rig::new(hash);
        let spec = LengthSpec {
            unit: Unit::Beats,
            count: 2,
        };
        rig.engine.set_length(One, spec);
        rig.press(Press::Loop(One), BEAT);
        // Ends loop one, just before it would end by itself.
        rig.press_late(Press::Loop(Two), 3 * BEAT - 1_000, late);
        rig.press(Press::Loop(One), 3 * BEAT + 5_000);
        rig.to(4 * BEAT);
        rig.state(One)
    };
    assert_eq!(opened(0), LoopState::Overdubbing);
    assert_eq!(opened(4_096), LoopState::Overdubbing);
}

/// Stop just before a set end, that comes in after it, and Play soon after.
#[test]
fn a_late_stop_before_a_set_end_does_not_eat_the_next_press() {
    for late in [0, 960] {
        let mut rig = Rig::new(hash);
        let set = LengthSpec {
            unit: Unit::Beats,
            count: 2,
        };
        rig.engine.set_length(One, set);
        rig.press(Press::Loop(One), BEAT);
        rig.press_late(Press::Stop, 3 * BEAT - 480, late);
        rig.press(Press::Loop(One), 3 * BEAT + 4_800);
        rig.to(4 * BEAT);
        assert_eq!(rig.state(One), LoopState::Playing, "late by {late}");
    }
}

fn fulls(rig: &Rig) -> usize {
    let full = |o: &&Out| matches!(o, Out::Full(_));
    rig.host.out.iter().filter(full).count()
}

#[test]
fn a_full_list_ends_a_closed_overdub_whose_input_is_still_coming() {
    let mut rig = Rig::new(hash);
    rig.shift = 9_600;
    rig.engine.set_length(One, FREE);
    let len = 6_000;
    rig.press(Press::Loop(One), BEAT);
    rig.press(Press::Loop(One), BEAT + len);
    rig.press(Press::Loop(One), BEAT + 2 * len);
    // The last layer that fits is that of round 128; closed in the next one,
    // long enough after its start to be meant.
    let close = BEAT + (MAX_LAYERS as u64 + 1) * len + 5_100;
    rig.press(Press::Loop(One), close);
    rig.to(close + 48_000);
    assert_eq!(usize::from(rig.engine.view(One).layers), MAX_LAYERS);
    assert_eq!(fulls(&rig), 1);
    // With layers undone there is room again.
    rig.engine.set(One, false, false, 1.0, 3);
    let run = rig.run;
    rig.press(Press::Loop(One), run + 100);
    rig.press(Press::Loop(One), run + 100 + 2 * len);
    rig.to(run + 48_000);
    assert!(rig.engine.view(One).layers >= 5);
    assert_eq!(fulls(&rig), 1);
}

#[test]
fn a_closed_overdub_without_memory_for_its_end_fades_out() {
    let mut rig = Rig::new(hash);
    rig.shift = 30_000;
    // A round of 4 beats takes 6 chunks.
    rig.record(One, BEAT, 4);
    rig.to(6 * BEAT + 12_000);
    rig.host.chunks = rig.host.taken + 1;
    // Its input runs past the one chunk there is after it is closed.
    let open = 9 * BEAT;
    rig.press(Press::Loop(One), open);
    rig.press(Press::Loop(One), open + 20_000);
    rig.to(open + 20_000 + 30_000 + 4_800);
    rig.settle();
    assert_eq!(fulls(&rig), 1);
    let layer = &rig.layers()[1].left;
    let edge = CHUNK_FRAMES;
    let heard = |k: usize| hash(open + 30_000 + k as u64);
    for (k, s) in layer.iter().enumerate().take(edge - FADE) {
        assert_eq!(*s, heard(k), "{k}");
    }
    assert!(
        layer
            .iter()
            .skip(edge - 2)
            .take(4_000)
            .all(|s| s.abs() < 0.01)
    );
    assert!(layer[edge - FADE / 2].abs() <= 0.75 * heard(edge - FADE / 2).abs());
}

#[test]
fn a_bounce_that_comes_late_opens_no_overdub() {
    for late in [0, 480, 768, 4_096] {
        for early in [false, true] {
            let mut rig = Rig::new(hash);
            let set = LengthSpec {
                unit: Unit::Beats,
                count: 2,
            };
            rig.engine.set_length(One, set);
            rig.press(Press::Loop(One), BEAT);
            if early {
                // It is finishing by the time of the press that bounces.
                rig.press_late(Press::Loop(One), 3 * BEAT - 5_000, late);
            }
            rig.press_late(Press::Loop(One), 3 * BEAT - 240, late);
            rig.press_late(Press::Loop(One), 3 * BEAT + 240, late);
            rig.to(4 * BEAT);
            assert_eq!(rig.state(One), LoopState::Playing, "{late} {early}");
        }
    }
}

#[test]
fn a_loop_pressed_just_before_song_play_ends_on_the_songs_beat() {
    let made = |late: u64| {
        let mut rig = Rig::stopped(hash);
        rig.block = 96;
        let play = 48_000;
        rig.press_late(Press::Loop(One), play - 480, late);
        rig.press(Press::Loop(One), play + 2 * BEAT);
        // Song Play at beat 9.25 shows a clock that is wrong after it.
        rig.press(Press::Loop(Two), play + 3 * BEAT);
        rig.press(Press::Loop(Two), play + 5 * BEAT);
        rig.to(play);
        rig.song_play(9.25);
        rig.to(play + 6 * BEAT);
        let wet = rig.to(play + 8 * BEAT);
        rig.settle();
        let offsets = [One, Two].map(|id| rig.engine.view(id).offset_beats);
        (wet, rig.layers(), offsets)
    };
    let (wet, layers, offsets) = made(0);
    assert_eq!(layers.len(), 2);
    for late in [960, 4_000] {
        let (w, l, o) = made(late);
        same_layers(&l, &layers, &format!("late by {late}"));
        assert_eq!(o, offsets);
        same(&w, &wet, 1e-6);
    }
}

/// A press just before the song stops, that comes in after it.
#[test]
fn a_recording_begun_just_before_song_stop_does_not_go_on() {
    for late in [0, 960] {
        let mut rig = Rig::new(hash);
        rig.block = 96;
        rig.press_late(Press::Loop(One), 4 * BEAT - 480, late);
        rig.to(4 * BEAT - 96);
        rig.song_stop();
        rig.to(6 * BEAT);
        assert_eq!(rig.state(One), LoopState::Empty, "late by {late}");
    }
}

/// How a loop comes in, for a sound that begins with its first beat.
fn first_hits(sound: fn(u64) -> f32, case: usize) -> (Vec<f32>, u64) {
    let mut rig = Rig::new(sound);
    let lp = Press::Loop(One);
    let end = 3 * BEAT;
    let mut from = end;
    if case == 1 {
        // A set length ends by itself.
        let set = LengthSpec {
            unit: Unit::Beats,
            count: 2,
        };
        rig.engine.set_length(One, set);
    }
    rig.press(lp, BEAT);
    match case {
        0 => rig.press(lp, end - 3_000),
        1 => {}
        _ => rig.press(lp, end),
    }
    let mut wet = rig.to(5 * BEAT + 4_800);
    match case {
        // A stopped loop that waits for its beat.
        3 => {
            rig.press(Press::Stop, 6 * BEAT);
            rig.press(lp, 9 * BEAT - 5_000);
            from = 9 * BEAT;
        }
        // Song Play on the bar the loop began a beat after.
        4 => {
            rig.song_stop();
            wet.extend(rig.to(8 * BEAT));
            rig.song_play(33.0);
            from = 8 * BEAT;
        }
        _ => {}
    }
    wet.extend(rig.to(12 * BEAT));
    (wet, from)
}

#[test]
fn a_hit_on_the_first_beat_is_whole_at_every_start() {
    // 1 ms long, every two beats.
    let hit = |run: u64| {
        let t = (run + BEAT) % (2 * BEAT);
        if t < 48 {
            0.5 * (std::f64::consts::TAU * (t as f64 + 4.0) / 16.0).sin() as f32
        } else {
            0.0
        }
    };
    for case in 0..5 {
        let (wet, from) = first_hits(hit, case);
        let from = from as usize;
        for i in 0..48 {
            let want = hit(BEAT + i as u64);
            let got = wet[from + i];
            assert!((got - want).abs() < 1e-3, "case {case}, frame {i}: {got}");
        }
        assert!(wet[from - 100..from].iter().all(|s| s.abs() < 0.03));
    }
}

#[test]
fn a_held_note_comes_in_without_a_step_at_every_start() {
    let held =
        |run: u64| (0.25 * (std::f64::consts::TAU * (run % 480) as f64 / 480.0 + 1.0).sin()) as f32;
    let most = 1.5 * 0.25 * std::f64::consts::TAU / 480.0;
    for case in 0..5 {
        let (wet, from) = first_hits(held, case);
        for (i, w) in wet.windows(2).enumerate() {
            let step = f64::from((w[1] - w[0]).abs());
            assert!(step <= most, "case {case}: {step} at {i}, start {from}");
        }
    }
}

#[test]
fn the_first_repeat_of_an_overdub_keeps_its_hit() {
    for shift in [0u64, 700] {
        // One hit, on the downbeat of the round that is overdubbed.
        let hit = move |run: u64| {
            let run = run.wrapping_sub(shift);
            if (5 * BEAT..5 * BEAT + 48).contains(&run) {
                0.5
            } else {
                0.0
            }
        };
        let mut rig = Rig::new(hit);
        rig.shift = shift as i64;
        rig.record(One, BEAT, 2);
        rig.press(Press::Loop(One), 4 * BEAT);
        rig.press(Press::Loop(One), 6 * BEAT);
        rig.to(7 * BEAT);
        let wet = rig.to(7 * BEAT + 100);
        assert!(wet[..48].iter().all(|s| *s == 0.5), "{:?}", &wet[..48]);
        assert!(wet[48..].iter().all(|s| *s == 0.0));
    }
}

#[test]
fn a_foot_late_on_the_downbeat_leaves_no_fragment() {
    let layers = |open: u64, close: u64, late: u64| {
        let mut rig = Rig::new(hash);
        rig.record(One, BEAT, 2);
        rig.press(Press::Loop(One), open);
        rig.press_late(Press::Loop(One), close, late);
        rig.to(close + 24_000);
        rig.settle();
        rig.layers()
    };
    // Rounds begin at beats 3, 5, 7. 100 ms are 4,800 frames.
    let meant = layers(5 * BEAT, 7 * BEAT, 0);
    assert_eq!(meant.len(), 2);
    for late in [0, 960] {
        let got = layers(5 * BEAT, 7 * BEAT + 4_800, late);
        assert_eq!(got.len(), 2, "{late}");
        same_layers(&got, &meant, "a late foot");
        assert_eq!(layers(5 * BEAT, 7 * BEAT + 4_801, late).len(), 3);
        // Opened in the same round: a short overdub is meant.
        assert_eq!(layers(7 * BEAT + 100, 7 * BEAT + 4_000, late).len(), 2);
    }
}

#[test]
fn a_shift_that_changes_does_not_open_a_layer_that_was_sent() {
    let mut rig = Rig::new(hash);
    rig.record(One, BEAT, 8);
    // Rounds begin at beat 9; it opens a beat later.
    let (round, open) = (9 * BEAT, 10 * BEAT);
    rig.press(Press::Loop(One), open);
    rig.to(open + BEAT);
    rig.shift = 9_600;
    // Closed just past a chunk, which was sent by the time this comes.
    let close = round + 5 * CHUNK_FRAMES as u64 - 1_000;
    rig.press_late(Press::Loop(One), close, 28_800);
    rig.to(close + 48_000);
    rig.settle();
    let layer = &rig.layers()[1].left;
    // As late as may be: half a second before it came.
    let end = (close - round) as usize + 28_800 - 24_000;
    // Blocks are 480 frames long, and the press comes at the start of one.
    let last = layer.iter().rposition(|s| *s != 0.0).unwrap();
    assert!(last.abs_diff(end + FADE) <= 480, "{last} {end}");
    let raw = |k: usize| hash(round + k as u64).abs();
    assert_eq!(layer[last - FADE - 10].abs(), raw(last - FADE - 10));
    let faded = (last - 20..last)
        .map(|k| layer[k].abs())
        .fold(0.0, f32::max);
    assert!(faded < 0.1, "{faded}");
}

/// Three loud layers from the song, undone and shown again at once.
#[test]
fn layers_of_a_loaded_loop_are_undone_and_come_back_without_a_step() {
    let tone = sine(BEAT as f64, 50.0);
    let samples: Vec<f32> = (0..2 * BEAT).map(|run| tone(run + 120)).collect();
    let three = || {
        let mut new = loaded(&samples, 2);
        for layer in &mut new.layers[1..3] {
            *layer = Some(LoadedLayer {
                audio: LayerAudio::from_samples(&samples, &samples),
                speed: 1.0,
                reversed: false,
            });
        }
        new
    };
    let most = 3.0 * 1.5 * 0.25 * std::f64::consts::TAU / 480.0;
    for (playing, wait) in [(true, 0), (true, 9_120), (false, 0), (false, 9_120)] {
        let mut rig = Rig::new(sine(BEAT as f64, 50.0));
        let mut wet = Vec::new();
        if playing {
            rig.record(One, BEAT, 2);
            wet.extend(rig.to(6 * BEAT));
        }
        assert!(rig.engine.load(One, three()).is_ok());
        for shown in [1, 3, 2, 3] {
            wet.extend(rig.to(rig.run + wait));
            rig.engine.set(One, false, false, 1.0, shown);
        }
        wet.extend(rig.to(rig.run + BEAT));
        if !playing {
            assert!(wet.iter().all(|s| *s == 0.0));
            rig.press(Press::Loop(One), rig.run);
        }
        for shown in [3, 1, 3] {
            rig.engine.set(One, false, false, 1.0, shown);
            wet.extend(rig.to(rig.run + BEAT + 120));
        }
        let peak = wet
            .iter()
            .rev()
            .take(4_800)
            .fold(0.0f32, |p, s| p.max(s.abs()));
        assert!(peak > 0.7, "all three play again: {peak}");
        for (i, w) in wet.windows(2).enumerate() {
            let step = f64::from((w[1] - w[0]).abs());
            assert!(step <= most, "playing {playing}, {wait}: {step} at {i}");
        }
    }
}

#[test]
fn a_first_layer_without_a_frame_is_dropped_after_a_long_gap() {
    for places in [0, 1, 2] {
        let mut rig = Rig::new(hash);
        rig.shift = 9_600;
        rig.press(Press::Loop(One), BEAT);
        // Not a frame of it is in when the blocks stop.
        rig.to(BEAT + 4_800);
        assert_eq!(rig.state(One), LoopState::Recording);
        rig.host.chunks = rig.host.taken + places;
        rig.run += 60_000;
        rig.settle();
        assert!(fulls(&rig) <= 1, "{places}: {} times", fulls(&rig));
        if places == 0 {
            assert_eq!(rig.state(One), LoopState::Empty);
        }
        // It can be used again.
        rig.host.chunks = usize::MAX;
        rig.press(Press::Clear(One), rig.run);
        let from = (rig.run / BEAT + 2) * BEAT;
        rig.to(from - 480);
        rig.record(One, from, 2);
        rig.to(from + 3 * BEAT);
        assert_eq!(rig.state(One), LoopState::Playing);
    }
}

/// Song Stop had stopped the loop when the press came: it starts and is
/// stopped at once.
#[test]
fn a_late_press_before_song_stop_leaves_the_loop_its_place() {
    for (late, finished) in [
        (960, true),
        (960, false),
        (4_096, true),
        (0, true),
        (0, false),
    ] {
        let mut rig = Rig::new(hash);
        rig.block = 96;
        // From beat 2 of a bar.
        rig.press(Press::Loop(One), 6 * BEAT);
        let stop = if finished {
            rig.press(Press::Loop(One), 10 * BEAT);
            let stop = 13 * BEAT + 9_600;
            rig.press_late(Press::Loop(One), stop - 480, late);
            stop
        } else {
            // The recording's end, a little after the beat it is taken for.
            let stop = 10 * BEAT + 1_440;
            rig.press_late(Press::Loop(One), stop - 480, late);
            stop
        };
        rig.to(stop);
        rig.song_stop();
        rig.to(stop + 2 * BEAT);
        let what = format!("late by {late}, finished {finished}");
        assert_eq!(rig.state(One), LoopState::Stopped, "{what}");
        assert_eq!(rig.engine.view(One).offset_beats, 2.0, "{what}");
        rig.song_play(16.0);
        let now = rig.run;
        rig.to(now + 480);
        let wet = rig.to(now + BEAT);
        // The bar's first beat is the loop's third.
        let layers = rig.layers();
        let first = &layers[0].left;
        let at = 2 * BEAT as usize;
        same(&wet, &first[at + 480..at + BEAT as usize], 1e-6);
    }
}

/// A host whose run frames jump far ahead and back again and again.
#[test]
fn run_frames_at_their_limit_do_not_overflow() {
    let mut rig = Rig::new(hash);
    rig.record(One, BEAT, 2);
    rig.to(4 * BEAT);
    let facts = rig.facts();
    for i in 0..40_000u64 {
        let run = [1 << 50, 0, (1 << 50) - 7, 5, u64::MAX, 1 << 62][i as usize % 6];
        let press = [Press::Loop(One), Press::Loop(Two), Press::Stop][i as usize % 3];
        if i % 5 == 0 {
            rig.engine.press(TimedPress {
                press,
                run,
                source: LoopSource::LiveAudio,
            });
        }
        let (mut l, mut r) = ([0.1; 8], [0.1; 8]);
        let facts = BlockFacts { run, ..facts };
        rig.engine.process(&mut l, &mut r, &facts, &mut rig.host);
        assert!(l.iter().chain(&r).all(|s| s.is_finite()));
        rig.host.out.clear();
    }
}

/// The blocks stay away while an overdub's round ends, and come back with a
/// stop: what fades out then is all written.
#[test]
fn a_stop_right_after_a_long_gap_has_no_step() {
    // Loudest at each beat, and 0 where the blocks stop.
    let tone = sine(BEAT as f64, 50.0);
    let mut rig = Rig::new(move |run| tone(run + 120));
    rig.record(One, BEAT, 2);
    rig.press(Press::Loop(One), 5 * BEAT);
    rig.to(7 * BEAT - 600);
    // Just before the start of a later round.
    rig.run = 9 * BEAT - 120;
    rig.press(Press::Stop, rig.run);
    let wet = rig.to(9 * BEAT + 480);
    let most = 2.0 * 1.5 * 0.25 * std::f64::consts::TAU / 480.0;
    for (i, w) in wet.windows(2).enumerate() {
        let step = f64::from((w[1] - w[0]).abs());
        assert!(step <= most, "{step} at {i}");
    }
}

/// The press was made before the blocks stayed away and comes after: the
/// recording ends at the gap, as if it had come on time.
#[test]
fn a_press_from_before_a_long_gap_keeps_what_was_played() {
    for late in [0, 2_000] {
        let mut rig = Rig::new(hash);
        rig.press_late(Press::Loop(One), BEAT + 700, late);
        rig.to(BEAT + 1_440);
        rig.run += 90_000;
        rig.settle();
        assert_eq!(rig.state(One), LoopState::Playing, "{late}");
        let left = &rig.layers()[0].left;
        assert_eq!(left.len() as u64, BEAT, "{late}");
        assert_eq!(left[..1_440], input(BEAT, 1_440)[..], "{late}");
    }
}

/// Ten seconds of a chord of detuned partials, held all the time.
static PAD: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
    let notes = [110.0, 164.8, 220.0, 261.6, 329.6];
    let partials: Vec<[f64; 3]> = notes
        .into_iter()
        .enumerate()
        .flat_map(|(i, f)| [(i, f - 0.3), (i, f + 0.4)])
        .flat_map(|(i, f)| (1..=3).map(move |k| [f * f64::from(k), i as f64, f64::from(k * k)]))
        .collect();
    (0..480_000)
        .map(|run| {
            let t = run as f64 / SR;
            let tone = |[f, phase, k]: &[f64; 3]| (std::f64::consts::TAU * f * t + phase).sin() / k;
            (0.06 * partials.iter().map(tone).sum::<f64>()) as f32
        })
        .collect()
});

fn pad(run: u64) -> f32 {
    PAD.get(run as usize).copied().unwrap_or(0.0)
}

/// The layer of `len` frames that the input from `from` on makes, with a join
/// of `join` frames. A long one is lowered by as much as its two sides match.
fn joined(sound: &dyn Fn(u64) -> f32, from: u64, len: usize, join: usize) -> Vec<f32> {
    let rise = |i: usize| {
        let part = (i + 1) as f64 / (join + 1) as f64;
        (part * std::f64::consts::FRAC_PI_2).sin() as f32
    };
    let mut layer: Vec<f32> = (0..len as u64).map(|k| sound(from + k)).collect();
    let before: Vec<f32> = (from - join as u64..from).map(sound).collect();
    let end = &mut layer[len - join..];
    let sum = |a: &[f32], b: &[f32]| -> f64 {
        let pairs = a.iter().zip(b);
        pairs.map(|(a, b)| f64::from(*a) * f64::from(*b)).sum()
    };
    let most = (sum(end, end) * sum(&before, &before)).sqrt();
    let alike = if join == LONG && most > 0.0 {
        (sum(end, &before) / most).max(0.0) as f32
    } else {
        0.0
    };
    for (i, (end, before)) in end.iter_mut().zip(before).enumerate() {
        let (out, into) = (rise(join - 1 - i), rise(i));
        *end = (*end * out + before * into) / (1.0 + alike * 2.0 * into * out).sqrt();
    }
    layer
}

#[track_caller]
fn exactly(got: &[f32], want: &[f32], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    // The match of the two sides of a long join is rounded another way here.
    let first = got.iter().zip(want).position(|(a, b)| (a - b).abs() > 1e-6);
    assert_eq!(first, None, "{what}");
}

#[test]
fn a_held_chord_gets_the_long_join() {
    let (from, len) = (3 * BEAT, 2 * BEAT as usize);
    let end = from + len as u64;
    for (block, late, shift) in [
        (480, 0, 0),
        (77, 0, 700),
        (4_096, 0, 9_600),
        (480, 960, 0),
        (480, 4_096, 700),
        (77, 9_600, 0),
        (64, 0, 48_000),
    ] {
        for case in 0..5 {
            let what = format!("block {block}, late {late}, shift {shift}, case {case}");
            let mut rig = Rig::new(move |run| {
                let heard = run.wrapping_sub(shift as u64);
                on(from - 48_000, end + 24_000, pad)(heard)
            });
            rig.block = block;
            rig.shift = shift;
            let count = if case == 1 { 2 } else { 0 };
            let unit = if case == 2 { Unit::Free } else { Unit::Beats };
            rig.engine.set_length(One, LengthSpec { unit, count });
            rig.engine.set(One, case == 3, case == 4, 1.0, 0);
            rig.press_late(Press::Loop(One), from, late);
            if case != 1 {
                rig.press_late(Press::Loop(One), end, late);
            }
            rig.to(end + 24_000);
            rig.settle();
            let layers = rig.layers();
            assert_eq!(layers.len(), 1, "{what}");
            exactly(&layers[0].left, &joined(&pad, from, len, LONG), &what);
        }
    }
}

#[test]
fn a_held_chord_trimmed_far_back_gets_the_long_join() {
    // Pressed 2.06 s after the end it is taken for: the input there is gone
    // from the holding buffer, and a chunk ends within the join.
    let mut rig = Rig::new(pad);
    rig.song.bpm = 57.6;
    let unit = Unit::Bars;
    rig.engine.set_length(One, LengthSpec { unit, count: 0 });
    let (from, bar) = (50_000, 4 * 50_000);
    let chunk = core_dsp::looper::CHUNK_FRAMES as u64;
    assert!((FADE as u64..LONG as u64).contains(&(bar % chunk)));
    rig.press(Press::Loop(One), from);
    rig.to(from);
    rig.press(Press::Loop(One), from + bar + 99_000);
    rig.to(from + bar + 104_000);
    rig.settle();
    let want = joined(&pad, from, bar as usize, LONG);
    exactly(&rig.layers()[0].left, &want, "a bar");
}

#[test]
fn each_round_of_a_held_overdub_gets_the_long_join() {
    let len = 2 * BEAT as usize;
    // Rounds begin at beats 5, 7 and 9; it is pressed on them, or a little
    // before the first, which makes one more layer.
    for (open, close, late, first) in [
        (5 * BEAT, 9 * BEAT, 0, 5),
        (5 * BEAT, 9 * BEAT, 960, 5),
        (5 * BEAT, 9 * BEAT + 3_000, 4_096, 5),
        (5 * BEAT, 7 * BEAT, 0, 5),
        (5 * BEAT - 2_000, 7 * BEAT, 0, 5),
    ] {
        let mut rig = Rig::new(pad);
        rig.record(One, BEAT, 2);
        rig.press_late(Press::Loop(One), open, late);
        rig.press_late(Press::Loop(One), close, late);
        rig.to(12 * BEAT);
        rig.settle();
        let layers = rig.layers();
        let rounds = (close / BEAT - first) / 2;
        let skip = layers.len() - rounds as usize;
        assert_eq!(skip, if open < 5 * BEAT { 2 } else { 1 });
        for (i, layer) in layers[skip..].iter().enumerate() {
            let from = (first + 2 * i as u64) * BEAT;
            let what = format!("{open} {close} {late}: round {i}");
            exactly(&layer.left, &joined(&pad, from, len, LONG), &what);
        }
    }
}

#[test]
fn an_overdub_that_does_not_fill_its_round_keeps_the_short_join() {
    // Closed 20 ms before the round's end, also when that comes late and the
    // long join is made already.
    for late in [0, 960, 4_096] {
        let made = |sound: fn(u64) -> f32| {
            let mut rig = Rig::new(sound);
            rig.record(One, BEAT, 2);
            rig.press_late(Press::Loop(One), 5 * BEAT, late);
            rig.press_late(Press::Loop(One), 7 * BEAT - 960, late);
            rig.to(9 * BEAT);
            rig.settle();
            rig.layers().remove(1).left
        };
        let got = made(pad);
        let end = 2 * BEAT as usize;
        let raw: Vec<f32> = (5 * BEAT..7 * BEAT).map(pad).collect();
        exactly(&got[..end - 960], &raw[..end - 960], "until its end");
        assert!(got[end - 960 + FADE..end - FADE].iter().all(|s| *s == 0.0));
    }
}

/// A hit of 1.9 kHz over a low thump.
fn hit_at(at: u64, level: f64) -> impl Fn(u64) -> f32 {
    move |run| {
        let Some(t) = run.checked_sub(at).map(|t| t as f64 / SR) else {
            return 0.0;
        };
        let click = (std::f64::consts::TAU * 1_900.0 * t).sin() * (-t * 250.0).exp();
        let thump = (std::f64::consts::TAU * 80.0 * t).sin() * (-t * 22.0).exp();
        (level * (click + 0.4 * thump)) as f32
    }
}

/// Plucks every quarter of a second from run frame `from` on.
fn plucks(from: u64) -> impl Fn(u64) -> f32 {
    let line = [110.0, 220.0, 261.6, 329.6, 440.0, 329.6, 261.6, 220.0];
    move |run| {
        let mut out = 0.0;
        for i in 0..32u64 {
            let Some(t) = run.checked_sub(from + i * 12_000) else {
                break;
            };
            let t = t as f64 / SR;
            let f = line[i as usize % 8];
            for k in 1..=6 {
                let k = f64::from(k);
                let level = (t / 0.002).min(1.0) * (-t * (3.0 + k)).exp() / k;
                out += (std::f64::consts::TAU * f * k * t).sin() * level;
            }
        }
        (0.2 * out) as f32
    }
}

#[test]
fn hits_and_plucks_keep_the_short_join() {
    let (from, len) = (3 * BEAT, 2 * BEAT as usize);
    let end = from + len as u64;
    type Sound = Box<dyn Fn(u64) -> f32>;
    type Made = fn(u64, u64) -> Sound;
    let sounds: [(&str, Made); 9] = [
        ("a hit on beat one", |from, _| Box::new(hit_at(from, 0.5))),
        ("a pickup", |_, end| Box::new(hit_at(end - 2_880, 0.5))),
        ("a pickup on a pad", |_, end| {
            let hit = hit_at(end - 2_880, 0.15);
            Box::new(move |run| pad(run) + hit(run))
        }),
        ("a pickup before the start, on a pad", |from, _| {
            let hit = hit_at(from - 2_880, 0.15);
            Box::new(move |run| pad(run) + hit(run))
        }),
        ("plucks from the start on", |from, _| Box::new(plucks(from))),
        ("plucks all the time", |_, _| Box::new(plucks(0))),
        ("a chord from the start on", |from, _| {
            Box::new(on(from, u64::MAX, pad))
        }),
        ("a hit on a pad", |from, _| {
            let hit = hit_at(from, 0.15);
            Box::new(move |run| pad(run) + hit(run))
        }),
        ("a chord that stops before the end", |_, end| {
            Box::new(on(0, end - 2_000, pad))
        }),
    ];
    for (what, sound) in sounds {
        for late in [0, 960] {
            let mut rig = Rig::new(sound(from, end));
            rig.press_late(Press::Loop(One), from, late);
            rig.press_late(Press::Loop(One), end, late);
            rig.to(end + 24_000);
            rig.settle();
            let want = joined(&*sound(from, end), from, len, FADE);
            assert!(rig.layers()[0].left == want, "{what}");
        }
    }
}

#[test]
fn a_loop_under_600_ms_keeps_the_short_join() {
    for (len, join) in [(28_799, FADE), (28_800, LONG)] {
        let mut rig = Rig::new(pad);
        rig.engine.set_length(One, FREE);
        rig.press(Press::Loop(One), 72_000);
        rig.press(Press::Loop(One), 72_000 + len);
        rig.settle();
        rig.settle();
        let want = joined(&pad, 72_000, len as usize, join);
        exactly(&rig.layers()[0].left, &want, &format!("{len} frames"));
    }
}

#[test]
fn noise_and_silence_decide_the_same_every_time() {
    let (from, len) = (3 * BEAT, 2 * BEAT as usize);
    let end = from + len as u64;
    let mut long = [0, 0];
    for i in 0..24u64 {
        // Around -50 dBFS; then louder by about 6 dB from the end or the
        // start on.
        let near_silence = i < 12;
        let level = if near_silence {
            0.0061 + 0.0001 * i as f32
        } else {
            0.2
        };
        let step = 1.7 + 0.05 * (i % 12) as f32;
        let edge = if i % 2 == 0 { from } else { end - 2_400 };
        let sound = move |run: u64| {
            let up = !near_silence && (edge..edge + 2_400).contains(&run);
            steady(run ^ i << 32) * level * if up { step } else { 1.0 }
        };
        let made = |block, late, shift: u64| {
            let mut rig = Rig::new(move |run| sound(run.wrapping_sub(shift)));
            rig.block = block;
            rig.shift = shift as i64;
            rig.press_late(Press::Loop(One), from, late);
            rig.press_late(Press::Loop(One), end, late);
            rig.to(end + 24_000);
            rig.settle();
            rig.layers().remove(0).left
        };
        let want = made(4_096, 0, 0);
        let join = [FADE, LONG].map(|join| joined(&sound, from, len, join));
        let is = |join: &Vec<f32>| want.iter().zip(join).all(|(a, b)| (a - b).abs() <= 1e-6);
        assert!(join.iter().any(is), "{i}: neither join");
        long[usize::from(!near_silence)] += usize::from(is(&join[1]));
        for (block, late, shift) in [(77, 0, 0), (480, 960, 0), (64, 4_096, 0), (512, 700, 960)] {
            let what = format!("{i}: block {block}, late {late}, shift {shift}");
            exactly(&made(block, late, shift), &want, &what);
        }
    }
    // The levels lie on both sides of each limit.
    assert!(long.iter().all(|n| (1..12).contains(n)), "{long:?}");
}

#[test]
fn a_held_sound_is_no_louder_when_its_loop_comes_in() {
    let rms = |s: &[f32]| (s.iter().map(|s| f64::from(s * s)).sum::<f64>() / s.len() as f64).sqrt();
    let windows = |s: &[f32]| s.chunks(1_200).map(rms).collect::<Vec<_>>();
    let most = |s: &[f32]| windows(s).into_iter().fold(0.0, f64::max);
    for early in [0, 3_000] {
        for overdub in [false, true] {
            let mut rig = Rig::new(pad);
            rig.press(Press::Loop(One), 3 * BEAT);
            rig.press(Press::Loop(One), 5 * BEAT - early);
            if overdub {
                rig.press(Press::Loop(One), 7 * BEAT);
                rig.press(Press::Loop(One), 9 * BEAT);
            }
            let wet = rig.to(15 * BEAT);
            let at = |beat: u64| (beat * BEAT) as usize;
            // The first replay against the later ones, all joins included.
            let (from, later) = if overdub { (9, 11) } else { (5, 7) };
            let first = most(&wet[at(from) - 4_800..at(from) + 9_600]);
            let rest = most(&wet[at(later) - 4_800..at(later + 2) + 9_600]);
            assert!(first <= rest * 1.001, "{early} {overdub}: {first} {rest}");
        }
    }
}

#[test]
fn a_gap_over_the_set_end_takes_no_extra_chunk() {
    let mut rig = Rig::new(hash);
    let set = LengthSpec {
        unit: Unit::Beats,
        count: 2,
    };
    rig.engine.set_length(One, set);
    rig.press(Press::Loop(One), BEAT);
    rig.to(3 * BEAT - 4_800);
    // 48,000 frames take 3 chunks; 2 are kept back.
    assert_eq!(rig.host.taken, 5);
    rig.host.chunks = rig.host.taken;
    rig.run += 24_000;
    rig.settle();
    assert_eq!(fulls(&rig), 0);
    assert_eq!(rig.host.taken, 5);
    let left = &rig.layers()[0].left;
    assert_eq!(left.len() as u64, 2 * BEAT);
}

/// Random numbers from 0 to 1.
struct Chance(u64);

impl Chance {
    fn next(&mut self) -> f64 {
        self.0 += 1;
        f64::from(steady(self.0)) + 0.5
    }

    fn within(&mut self, from: f64, to: f64) -> f64 {
        from + (to - from) * self.next()
    }
}

/// Sounds of 2.5 seconds, to be looped from 1 second on for 1.2 seconds.
const CLIP: usize = 120_000;

fn pitch(note: f64) -> f64 {
    440.0 * 2f64.powf((note - 69.0) / 12.0)
}

/// A sine that gets `keep` times as loud from frame to frame.
fn wave(f: f64, phase: f64, keep: f64) -> impl Iterator<Item = f64> {
    let (turn_y, turn_x) = (std::f64::consts::TAU * f / SR).sin_cos();
    let mut at = phase.sin_cos();
    std::iter::from_fn(move || {
        let (y, x) = at;
        at = (
            keep * (y * turn_x + x * turn_y),
            keep * (x * turn_x - y * turn_y),
        );
        Some(y)
    })
}

/// Adds tones that go on all the time: each a frequency and a level.
fn add_tones(clip: &mut [f64], tones: &[(f64, f64)], chance: &mut Chance) {
    for (f, level) in tones {
        let wave = wave(*f, chance.within(0.0, std::f64::consts::TAU), 1.0);
        for (s, wave) in clip.iter_mut().zip(wave) {
            *s += level * wave;
        }
    }
}

/// Detuned pairs of strings with four partials each.
fn add_pad(clip: &mut [f64], notes: &[f64], detune: f64, chance: &mut Chance) {
    let tones: Vec<_> = notes
        .iter()
        .flat_map(|n| [pitch(*n) - detune, pitch(*n) + detune])
        .flat_map(|f| (1..=4).map(move |k| (f * f64::from(k), 0.05 / f64::from(k * k))))
        .collect();
    add_tones(clip, &tones, chance);
}

/// A pluck that decays by 8.7 dB each `decay` seconds, its high partials
/// faster.
fn pluck(f: f64, decay: f64, chance: &mut Chance) -> Vec<f64> {
    // Until it is 60 dB down.
    let mut out = vec![0.0; (7.0 * decay * SR) as usize];
    for k in 1..=8 {
        let k = f64::from(k);
        let phase = 0.6 * chance.next();
        let decay = decay / (1.0 + 0.25 * (k - 1.0));
        let wave = wave(f * k, phase, (-1.0 / (decay * SR)).exp());
        for (i, (s, wave)) in out.iter_mut().zip(wave).enumerate() {
            *s += (i as f64 / 96.0).min(1.0) / k * wave;
        }
    }
    out
}

/// Adds `sound` from `at` seconds on.
fn add_at(clip: &mut [f64], at: f64, level: f64, sound: &[f64]) {
    let start = (at * SR).max(0.0) as usize;
    for (to, s) in clip.iter_mut().skip(start).zip(sound) {
        *to += level * s;
    }
}

/// Notes every `every` seconds: played a little unevenly, and the loop is
/// pressed up to 15 ms beside them.
fn onsets(every: f64, chance: &mut Chance) -> Vec<f64> {
    let off = 1.0 + chance.within(-0.015, 0.015);
    let first = -(1.0 / every) as i32;
    (first..)
        .map(|k| off + f64::from(k) * every)
        .take_while(|t| *t < 2.5)
        .map(|t| t + chance.within(-0.005, 0.005))
        .collect()
}

/// The layer that `clip` makes, looped from 1 second on for `len` frames, and
/// whether it got the long join.
fn looped(clip: Vec<f64>, len: usize) -> (Vec<f32>, bool) {
    let clip: std::rc::Rc<[f32]> = clip.into_iter().map(|s| s as f32).collect();
    let input = std::rc::Rc::clone(&clip);
    let mut rig = Rig::new(move |run| input.get(run as usize).copied().unwrap_or(0.0));
    rig.block = 4_096;
    rig.engine.set_length(One, FREE);
    rig.press(Press::Loop(One), 48_000);
    rig.press(Press::Loop(One), 48_000 + len as u64);
    rig.settle();
    rig.settle();
    let layer = rig.layers().remove(0).left;
    let raw = &clip[48_000..48_000 + len];
    assert_eq!(layer[..len - LONG], raw[..len - LONG]);
    let long = layer[len - LONG..len - FADE] != raw[len - LONG..len - FADE];
    (layer, long)
}

/// How many of `n` such sounds get the long join.
fn long_joins(n: u64, sound: impl Fn(&mut [f64], &mut Chance)) -> usize {
    let long = |i: &u64| {
        let mut clip = vec![0.0; CLIP];
        sound(&mut clip, &mut Chance(i << 32));
        looped(clip, 57_600).1
    };
    (0..n).filter(long).count()
}

#[test]
fn riffs_and_strums_that_ring_keep_the_short_join() {
    const N: u64 = 20;
    let scale = [0.0, 3.0, 5.0, 7.0, 10.0, 12.0, 15.0];
    for every in [0.125, 0.15, 0.25] {
        let long = long_joins(N, |clip, chance| {
            let root = 45.0 + (24.0 * chance.next()).floor();
            let notes = scale.map(|n| pluck(pitch(root + n), 0.5, chance));
            for at in onsets(every, chance) {
                let note = &notes[(chance.next() * 6.99) as usize];
                add_at(clip, at, 0.2 * chance.within(0.7, 1.0), note);
            }
        });
        println!("plucks every {every} s: {long} of {N}");
        assert!(long as u64 * 20 <= N, "plucks every {every} s: {long}");
    }
    let long = long_joins(N, |clip, chance| {
        let root = 45.0 + (12.0 * chance.next()).floor();
        let notes = [0.0, 3.0, 7.0, 12.0].map(|n| pluck(pitch(root + n), 0.25, chance));
        for at in onsets(0.125, chance) {
            let level = 0.08 * chance.within(0.6, 1.0);
            for (i, note) in notes.iter().enumerate() {
                add_at(clip, at + 0.004 * i as f64, level, note);
            }
        }
    });
    println!("strums: {long} of {N}");
    assert!(long as u64 * 20 <= N, "strums: {long}");
}

#[test]
fn every_held_sound_gets_the_long_join() {
    const N: u64 = 20;
    let chord = |chance: &mut Chance| {
        let root = 45.0 + (24.0 * chance.next()).floor();
        [0.0, 3.0, 7.0, 12.0].map(|n| root + n)
    };
    type Sound<'a> = &'a dyn Fn(&mut [f64], &mut Chance);
    let sounds: [(&str, Sound); 5] = [
        ("pad", &|clip, chance| {
            add_pad(clip, &chord(chance), 0.35, chance)
        }),
        ("wide pad", &|clip, chance| {
            add_pad(clip, &chord(chance), 2.0, chance);
        }),
        ("organ", &|clip, chance| {
            for note in chord(chance) {
                let tones = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0].map(|k| (pitch(note) * k, 0.03));
                add_tones(clip, &tones, chance);
            }
        }),
        ("low E", &|clip, chance| {
            let tones = [1.0, 2.0, 3.0, 4.0].map(|k| (pitch(28.0) * k, 0.3 / (k * k)));
            add_tones(clip, &tones, chance);
        }),
        ("noise", &|clip, chance| {
            clip.iter_mut().for_each(|s| *s = chance.within(-0.3, 0.3));
        }),
    ];
    for (what, sound) in sounds {
        let long = long_joins(N, sound);
        println!("{what}: {long} of {N}");
        assert_eq!(long as u64, N, "{what}");
    }
}

/// The level of some frames, in dB.
fn level(frames: &[f32]) -> f64 {
    let sum: f64 = frames.iter().map(|s| f64::from(*s).powi(2)).sum();
    10.0 * (sum / frames.len() as f64).log10()
}

/// How far the 20 ms windows in the long join of `layer` rise above the louder
/// of the 100 ms on either side of it.
fn swell(layer: &[f32]) -> f64 {
    let (rest, join) = layer.split_at(layer.len() - LONG);
    let around = level(&rest[rest.len() - LONG..]).max(level(&layer[..LONG]));
    let windows = join.windows(960).step_by(48).map(level);
    windows.fold(f64::MIN, f64::max) - around
}

#[test]
fn a_steady_sine_keeps_its_level_through_the_long_join() {
    for f in [100.0, 440.0, 1_000.0] {
        let mut clip = vec![0.0; CLIP];
        add_tones(&mut clip, &[(f, 0.3)], &mut Chance(0));
        let (layer, long) = looped(clip, 57_600);
        assert!(long);
        let whole = level(&layer[..LONG]);
        for (i, window) in layer.windows(960).enumerate().skip(50_000) {
            let off = level(window) - whole;
            assert!(off.abs() <= 0.2, "{f} Hz: {off} dB at {i}");
        }
    }
}

#[test]
fn the_long_join_of_a_pad_does_not_swell() {
    let (mut most, mut plain) = (Vec::new(), Vec::new());
    for i in 0..20 {
        let mut chance = Chance(i << 32);
        let mut clip = vec![0.0; CLIP];
        let root = 45.0 + (24.0 * chance.next()).floor();
        let chord = [0.0, 3.0, 7.0, 12.0].map(|n| root + n);
        add_pad(&mut clip, &chord, 0.35, &mut chance);
        let len = 48_000 + (20_000.0 * chance.next()) as usize;
        // The same with fades of equal power only.
        let input = |run: usize| clip[run] as f32;
        let mut same: Vec<f32> = (0..len).map(|k| input(48_000 + k)).collect();
        for (i, s) in same[len - LONG..].iter_mut().enumerate() {
            let part = (i + 1) as f32 / (LONG + 1) as f32 * std::f32::consts::FRAC_PI_2;
            *s = *s * part.cos() + input(48_000 - LONG + i) * part.sin();
        }
        plain.push(swell(&same));
        let (layer, long) = looped(clip, len);
        assert!(long);
        most.push(swell(&layer));
    }
    println!("{most:.2?}, by equal power {plain:.2?}");
    // A pad beats by itself: with no loop at all, a window in 100 ms of it is
    // more than 1 dB above the 100 ms on either side in 15 cases of 100.
    let over = |all: &[f64]| all.iter().filter(|swell| **swell > 1.0).count();
    assert!(over(&most) <= 3 && over(&most) < over(&plain), "{most:.2?}");
    assert!(most.iter().all(|swell| *swell <= 2.0), "{most:.2?}");
}

// Sound that comes by late (looper plan Task 12).

/// What a rig with everything in it gives when the song comes by `late`
/// frames after its place, from there on.
fn all_of_it(late: u64, block: usize) -> (Vec<f32>, Vec<Got>) {
    let mut rig = Rig::stopped(move |run| if run < late { 0.0 } else { hash(run - late) });
    rig.block = block;
    rig.arrival = late;
    let loaded = loaded(&noise(9, 3 * BEAT as usize), 3);
    assert!(rig.engine.load(Two, loaded).is_ok());
    // From a bar line: the place the first block has lies before it.
    rig.song_play(8.0);
    rig.song.run = 0;
    let at = |beat: u64| late + beat * BEAT;
    // The second press is late, the overdub goes over the loop's end.
    for run in [at(1), at(3) + 700, at(4), at(6)] {
        rig.press(Press::Loop(One), run);
    }
    let mut wet = rig.to(8 * BEAT + 1_111);
    rig.song_stop();
    wet.extend(rig.to(9 * BEAT));
    rig.song_play(2.5);
    wet.extend(rig.to(14 * BEAT));
    (wet, rig.layers())
}

#[test]
fn the_loops_come_by_with_the_song() {
    let (want, layers) = all_of_it(0, 480);
    assert!(layers.len() > 2, "{}", layers.len());
    for (late, block) in [(512, 480), (512, 64), (1, 480), (4_800, 1_024)] {
        let (wet, got) = all_of_it(late, block);
        let what = format!("{late} late, blocks of {block}");
        same_layers(&got, &layers, &what);
        let late = late as usize;
        assert!(wet[..late].iter().all(|s| *s == 0.0), "{what}");
        same(&wet[late..], &want[..want.len() - late], 1e-6);
    }
}

#[test]
fn a_song_that_stops_and_starts_at_once_is_followed_in_order() {
    let mut rig = Rig::stopped(|_| 0.0);
    let new = noise(9, 2 * BEAT as usize);
    let loop_ = LoadedLoop {
        offset_beats: 0.0,
        ..loaded(&new, 2)
    };
    assert!(rig.engine.load(One, loop_).is_ok());
    rig.arrival = 4_800;
    rig.block = 64;
    for _ in 0..5 {
        rig.song_play(0.0);
        rig.to(rig.run + 640);
        rig.song_stop();
        rig.to(rig.run + 640);
    }
    rig.to(rig.run + 9_600);
    assert_eq!(rig.state(One), LoopState::Stopped);
    rig.song_play(0.0);
    let from = rig.run;
    rig.to(from + 640);
    // It jumps before the loop has begun: it begins where the song is.
    rig.locate(1.25);
    let wet = rig.to(from + 640 + BEAT);
    let at = 30_000 - 4_800;
    let sounds = 4_800 + 640 + FADE;
    same(&wet[sounds..18_000], &new[at + sounds..at + 18_000], 1e-6);
}

#[test]
fn a_loop_that_plays_moves_with_the_song() {
    // More than half a beat too, and back.
    for (was, by) in [(0, 512), (512, 512), (0, 15_000), (15_000, -15_000)] {
        for len_beats in [Some(2), None] {
            let new = noise(9, 2 * BEAT as usize);
            let mut rig = Rig::stopped(|_| 0.0);
            rig.arrival = was;
            let loop_ = LoadedLoop {
                len_beats,
                offset_beats: 0.0,
                ..loaded(&new, 2)
            };
            assert!(rig.engine.load(One, loop_).is_ok());
            rig.song_play(0.0);
            rig.to(5 * BEAT);
            rig.arrival = was.wrapping_add_signed(by);
            let wet = rig.to(9 * BEAT);
            for (i, got) in wet.iter().enumerate().skip(FADE) {
                let at = 5 * BEAT + i as u64 - rig.arrival;
                let want = new[(at % (2 * BEAT)) as usize];
                assert!((got - want).abs() < 1e-6, "{was} {by} {len_beats:?}: {i}");
            }
        }
    }
}

#[test]
fn a_play_that_has_not_come_by_yet_moves_too() {
    for (was, now) in [(4_800u64, 9_600u64), (9_600, 4_800)] {
        let new = noise(9, 2 * BEAT as usize);
        let mut rig = Rig::stopped(|_| 0.0);
        rig.arrival = was;
        let loop_ = LoadedLoop {
            offset_beats: 0.0,
            ..loaded(&new, 2)
        };
        assert!(rig.engine.load(One, loop_).is_ok());
        rig.song_play(0.0);
        rig.to(960);
        rig.arrival = now;
        let wet = rig.to(3 * BEAT);
        let begins = now as usize - 960;
        assert!(wet[..begins].iter().all(|s| *s == 0.0), "{was} {now}");
        for (i, got) in wet[begins..].iter().enumerate().skip(FADE) {
            let want = new[i % new.len()];
            assert!((got - want).abs() < 1e-6, "{was} {now}: {i}");
        }
    }
}

#[test]
fn a_take_goes_on_when_the_song_comes_by_later() {
    for (unit, by) in [(AUTO_BEATS, 512), (FREE, 512), (AUTO_BEATS, 15_000)] {
        let mut rig = Rig::new(hash);
        rig.engine.set_length(One, unit);
        rig.shift = 700;
        rig.press(Press::Loop(One), BEAT);
        rig.press(Press::Loop(One), 3 * BEAT);
        rig.to(2 * BEAT);
        // What it reads now would be another.
        (rig.arrival, rig.shift) = (by, 900);
        rig.to(4 * BEAT);
        let wet = rig.to(6 * BEAT);
        rig.settle();
        let layers = rig.layers();
        assert_eq!(layers.len(), 1);
        let left = &layers[0].left;
        assert_eq!(left.len() as u64, 2 * BEAT);
        let n = left.len() - LONG;
        assert_eq!(left[LONG..n], input(BEAT + 700, 2 * BEAT)[LONG..n]);
        for (i, got) in wet.iter().enumerate() {
            let at = (3 * BEAT + i as u64 - by) % (2 * BEAT);
            assert!((got - left[at as usize]).abs() < 1e-6, "{by}: {i}");
        }
    }
}

#[test]
fn each_press_has_its_own_source() {
    let shifts = Shifts {
        audio: 700,
        instrument: 300,
    };
    let (audio, keys, song) = (
        (LoopSource::LiveAudio, 700),
        (LoopSource::LiveInstrument, 300),
        (LoopSource::Playback, 0),
    );
    // The recording's, the overdub's, and that of the presses that end them.
    for (first, over, ends) in [
        (audio, keys, song),
        (song, audio, keys),
        (keys, song, audio),
    ] {
        let mut rig = Rig::new(hash);
        rig.engine.set_length(One, FREE);
        for block in 0..30 {
            // All in one block, and late.
            let due = [(100, first), (6_000, ends), (8_000, over), (11_500, ends)];
            for (run, source) in due.into_iter().filter(|_| block == 3) {
                rig.engine.press(TimedPress {
                    press: Press::Loop(One),
                    run,
                    source: source.0,
                });
            }
            let facts = BlockFacts {
                shift: shifts,
                ..rig.facts()
            };
            let mut l = input(rig.run, 4_096);
            let mut r = l.clone();
            rig.engine.process(&mut l, &mut r, &facts, &mut rig.host);
            rig.run += 4_096;
        }
        let layers = rig.layers();
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].left[900], hash(100 + 900 + first.1));
        assert_eq!(layers[1].left[3_500], hash(6_000 + 3_500 + over.1));
    }
}

// Loops in buffers of their own.

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|s| s.to_bits()).collect()
}

/// Both loops recorded, layered and played over an input that never stops,
/// Loop 1 at half its level.
fn two_loops(routed: Option<[bool; 2]>, block: usize) -> Rig {
    let mut rig = Rig::new(hash);
    rig.block = block;
    rig.routed = routed;
    rig.record(One, BEAT, 2);
    rig.press(Press::Loop(Two), 4 * BEAT);
    rig.press(Press::Loop(Two), 7 * BEAT);
    rig.to(8 * BEAT);
    let shown = rig.engine.view(One).shown;
    rig.engine.set(One, false, false, 0.5, shown);
    rig.to(14 * BEAT);
    rig.press(Press::Stop, 14 * BEAT + 1_234);
    rig.to(15 * BEAT);
    rig
}

#[test]
fn an_unrouted_loop_is_added_as_before() {
    for block in [1, 64, 257, 1_024] {
        let (before, now) = (two_loops(None, block), two_loops(Some([false; 2]), block));
        assert!(bits(&before.main) == bits(&now.main), "block {block}");
        assert!(before.layers() == now.layers(), "block {block}");
        assert_eq!(before.layers().len(), 2);
    }
}

#[test]
fn a_routed_loop_leaves_the_dry_sound_alone() {
    for block in [64, 257, 1_024] {
        let before = two_loops(None, block);
        let rig = two_loops(Some([true; 2]), block);
        let dry = input(0, rig.run);
        assert!(bits(&rig.main) == bits(&dry), "block {block}");
        let [one, two] = &rig.ports;
        assert_eq!((one.len(), two.len()), (dry.len(), dry.len()));
        let sum: Vec<f32> = (dry.iter().zip(one).zip(two))
            .map(|((d, a), b)| d + a + b)
            .collect();
        same(&sum, &before.main, 1e-6);
        // At its level, which was turned down.
        let at = 9 * BEAT as usize;
        let want: Vec<f32> = input(BEAT, 12_000).iter().map(|s| 0.5 * s).collect();
        same(&one[at..at + 12_000], &want, 1e-6);
        // Nothing before it plays, and nothing after the Stop.
        assert!(one[..2 * BEAT as usize].iter().all(|s| *s == 0.0));
        let end = 14 * BEAT as usize + 1_234 + FADE;
        assert!(one[end..].iter().chain(&two[end..]).all(|s| *s == 0.0));
    }
}

#[test]
fn routing_one_loop_leaves_the_other() {
    let both = two_loops(Some([true; 2]), 480);
    let dry = input(0, both.run);
    for (k, routed) in [[true, false], [false, true]].into_iter().enumerate() {
        let rig = two_loops(Some(routed), 480);
        assert!(bits(&rig.ports[k]) == bits(&both.ports[k]), "loop {k}");
        assert!(rig.ports[1 - k].is_empty());
        let other = &both.ports[1 - k];
        assert!(other.iter().any(|s| s.abs() > 0.1));
        let want: Vec<f32> = dry.iter().zip(other).map(|(d, o)| d + o).collect();
        assert!(bits(&rig.main) == bits(&want), "loop {k}");
    }
}

#[test]
fn a_routed_loop_is_not_recorded_by_the_other() {
    for routed in [[false; 2], [true, false], [false, true], [true; 2]] {
        let layers = two_loops(Some(routed), 480).layers();
        for (layer, from) in layers.iter().zip([BEAT, 4 * BEAT]) {
            let n = layer.left.len() - FADE;
            let want = input(from, n as u64);
            assert!(layer.left[..n] == want, "{:?}, {routed:?}", layer.id);
        }
        assert_eq!([layers[0].id, layers[1].id], [One, Two]);
    }
}

/// Loop 1 is 0.5 all the time, and plays.
fn constant(routed: bool, block: usize) -> Rig {
    let mut rig = Rig::new(|_| 0.0);
    rig.block = block;
    rig.routed = Some([routed, false]);
    let new = loaded(&vec![0.5; 2 * BEAT as usize], 2);
    assert!(rig.engine.load(One, new).is_ok());
    rig.engine.resume(One, 0);
    rig.heard(4_800);
    rig
}

impl Rig {
    /// What Loop 1 gives in the next `frames`, wherever it goes. Nothing else
    /// may sound.
    fn heard(&mut self, frames: u64) -> Vec<f32> {
        self.ports[0].clear();
        let wet = self.to(self.run + frames);
        if self.routed == Some([true, false]) {
            assert!(wet.iter().all(|s| *s == 0.0));
            return std::mem::take(&mut self.ports[0]);
        }
        wet
    }
}

#[test]
fn a_gate_closes_and_opens_in_5_ms() {
    let most = 0.5 / FADE as f32 + 1e-6;
    for (routed, block) in [(true, 480), (false, 480), (true, 64), (false, 1_024)] {
        let mut rig = constant(routed, block);
        let mut open = constant(routed, block);
        assert!(rig.engine.close_gate(One));
        let down = rig.heard(960);
        assert!(largest_step(0.5, &down) <= most, "{routed}, {block}");
        assert!(down[..FADE - 1].iter().all(|s| *s > 0.0));
        assert!(down[FADE..].iter().all(|s| *s == 0.0));
        rig.engine.open_gates();
        let up = rig.heard(960);
        assert!(largest_step(0.0, &up) <= most, "{routed}, {block}");
        assert!(up[..FADE - 1].iter().all(|s| *s < 0.5));
        for (u, d) in up.iter().zip(&down).take(FADE) {
            assert!((u + d - 0.5).abs() < 1e-5, "{u} and {d}");
        }
        open.heard(960);
        assert!(bits(&open.heard(960)[FADE..]) == bits(&up[FADE..]));
        assert!(bits(&open.heard(9_600)) == bits(&rig.heard(9_600)));
        // Opened while it closes: from where it is, without a step.
        assert!(rig.engine.close_gate(One));
        let mut turned = rig.heard(100);
        rig.engine.open_gates();
        turned.extend(rig.heard(960));
        assert!(largest_step(0.5, &turned) <= most);
        assert!(turned[100 + FADE..].iter().all(|s| *s == 0.5));
    }
}

/// The largest step in `sound`, which comes after `before`.
fn largest_step(before: f32, sound: &[f32]) -> f32 {
    let steps = std::iter::once(&before).chain(sound).zip(sound);
    steps.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn a_closed_loop_keeps_its_time() {
    for routed in [true, false] {
        let play = |closed: bool| {
            let mut rig = Rig::new(on(0, 3 * BEAT, hash));
            rig.routed = Some([routed, false]);
            rig.record(One, BEAT, 2);
            rig.to(4 * BEAT);
            if closed {
                assert!(rig.engine.close_gate(One));
            }
            let quiet = rig.heard(10_000)[FADE..].iter().all(|s| *s == 0.0);
            assert_eq!(quiet, closed);
            rig.engine.open_gates();
            rig.heard(3 * BEAT)
        };
        let (closed, open) = (play(true), play(false));
        assert!(bits(&closed[FADE..]) == bits(&open[FADE..]));
        assert!(closed[..FADE] != open[..FADE]);
    }
}

#[test]
fn a_silent_loop_needs_no_gate() {
    let mut rig = Rig::new(|_| 0.0);
    assert!(!rig.engine.close_gate(One) && !rig.engine.close_gate(Two));
    let new = loaded(&vec![0.5; 2 * BEAT as usize], 2);
    assert!(rig.engine.load(One, new).is_ok());
    rig.to(480);
    assert_eq!(rig.state(One), LoopState::Stopped);
    assert!(!rig.engine.close_gate(One));
    // There is nothing to wait for, but it is shut: what starts now is silent
    // until the gates open.
    rig.engine.resume(One, 0);
    assert!(rig.to(4_800).iter().all(|s| *s == 0.0));
    assert_eq!(rig.state(One), LoopState::Playing);
    rig.engine.open_gates();
    let up = rig.to(9_600);
    assert!(largest_step(0.0, &up) <= 0.5 / FADE as f32 + 1e-6);
    assert!(up[FADE..].iter().all(|s| *s == 0.5));
    // It runs out after a Stop.
    rig.engine.set_options(Options {
        stop_at: StopAt::LoopEnd,
        ..options()
    });
    rig.press(Press::Stop, rig.run);
    rig.to(BEAT);
    assert_eq!(rig.state(One), LoopState::Ending);
    assert!(rig.engine.close_gate(One));
    // Asked again it goes on closing; then it is closed.
    rig.to(BEAT + 120);
    assert!(rig.engine.close_gate(One));
    assert!(rig.to(BEAT + 480)[120..].iter().all(|s| *s == 0.0));
    assert!(!rig.engine.close_gate(One));
    rig.to(4 * BEAT);
    assert_eq!(rig.state(One), LoopState::Stopped);
    // One that starts after the gates were opened is not faded in by them.
    rig.engine.open_gates();
    rig.engine.resume(One, BEAT);
    let start = rig.to(4 * BEAT + 480);
    let mut plain = constant(false, 480);
    plain.press(Press::Stop, plain.run);
    plain.to(2 * BEAT);
    plain.engine.resume(One, BEAT);
    assert!(bits(&start) == bits(&plain.to(2 * BEAT + 480)));
}

#[test]
fn a_loop_that_starts_while_the_other_closes_does_not_click() {
    let most = 0.5 / FADE as f32 + 1e-6;
    // Both loops change their way out, from the channel to a bus or back.
    for from in [false, true] {
        let mut rig = constant(from, 64);
        rig.routed = Some([from; 2]);
        let new = loaded(&vec![0.5; 2 * BEAT as usize], 2);
        assert!(rig.engine.load(Two, new).is_ok());
        rig.to(rig.run + 640);
        assert!(rig.engine.close_gate(One) && !rig.engine.close_gate(Two));
        rig.engine.resume(Two, 0);
        rig.main.clear();
        rig.ports = [Vec::new(), Vec::new()];
        rig.to(rig.run + 256);
        assert_eq!(rig.state(Two), LoopState::Playing);
        // The swap.
        rig.routed = Some([!from; 2]);
        rig.engine.open_gates();
        rig.to(rig.run + 1_024);
        // While a loop has no bus, its bus is silent.
        let [one, two] = rig.ports.map(|port| {
            let quiet = vec![0.0; 1_280 - port.len()];
            if from {
                [port, quiet].concat()
            } else {
                [quiet, port].concat()
            }
        });
        let (first, main) = if from { (0.5, 0.0) } else { (0.0, 0.5) };
        assert!(largest_step(first, &one) <= most, "{from}");
        assert!(largest_step(0.0, &two) <= most, "{from}");
        // Both come up there at once.
        assert!(largest_step(main, &rig.main) <= 2.0 * most, "{from}");
        assert!(largest_step(main, &rig.main[..256]) <= most, "{from}");
        let end = if from {
            rig.main[1_279]
        } else {
            one[1_279] + two[1_279]
        };
        assert_eq!(end, 1.0);
    }
}

#[test]
fn closing_one_gate_leaves_the_other_loop_alone() {
    let play = |closed: Option<LoopId>| {
        let mut rig = constant(true, 480);
        rig.routed = Some([true; 2]);
        let new = loaded(&vec![0.25; 2 * BEAT as usize], 2);
        assert!(rig.engine.load(Two, new).is_ok());
        rig.engine.resume(Two, 0);
        rig.to(9_600);
        rig.ports = [Vec::new(), Vec::new()];
        if let Some(id) = closed {
            assert!(rig.engine.close_gate(id));
        }
        rig.to(10_560);
        rig.ports
    };
    let [one, two] = play(None);
    assert!(one.iter().all(|s| *s == 0.5) && two.iter().all(|s| *s == 0.25));
    let [shut, other] = play(Some(One));
    assert!(shut[FADE..].iter().all(|s| *s == 0.0));
    assert!(bits(&other) == bits(&two));
    let [other, shut] = play(Some(Two));
    assert!(shut[FADE..].iter().all(|s| *s == 0.0));
    assert!(bits(&other) == bits(&one));
}

#[test]
fn a_loop_that_ends_while_its_gate_opens_starts_again_as_always() {
    let play = |closes: bool| {
        // Short blocks: a gate moves on to the end of one in which its loop
        // ends.
        let mut rig = constant(true, 64);
        if closes {
            assert!(rig.engine.close_gate(One));
        }
        rig.heard(480);
        rig.press(Press::Stop, rig.run);
        // Near the end of the fade that the Stop makes.
        rig.heard(200);
        if closes {
            rig.engine.open_gates();
        }
        rig.heard(4_800);
        assert_eq!(rig.state(One), LoopState::Stopped);
        rig.engine.resume(One, 1_000);
        rig.heard(960)
    };
    let (plain, again) = (play(false), play(true));
    assert!(plain[FADE..].iter().all(|s| *s == 0.5));
    assert!(bits(&again) == bits(&plain));
}

#[test]
fn a_loop_keeps_its_sides_wherever_it_goes() {
    for routed in [false, true] {
        let mut rig = Rig::new(|_| 0.0);
        let mut new = loaded(&vec![0.5; 2 * BEAT as usize], 2);
        let (left, right) = (vec![0.5; 2 * BEAT as usize], vec![0.25; 2 * BEAT as usize]);
        new.layers[0].as_mut().unwrap().audio = LayerAudio::from_samples(&left, &right);
        assert!(rig.engine.load(One, new).is_ok());
        rig.engine.resume(One, 0);
        let (mut main, mut own) = ([[0.0f32; 480]; 2], [[0.0f32; 480]; 2]);
        for _ in 0..2 {
            main = [[0.0; 480]; 2];
            let ([l, r], [left, right]) = (&mut main, &mut own);
            let outs = [routed.then_some(LoopOut { left, right }), None];
            let facts = rig.facts();
            rig.engine.process_split(l, r, &facts, &mut rig.host, outs);
            rig.run += 480;
        }
        let (there, not) = if routed { (own, main) } else { (main, own) };
        assert_eq!(there, [[0.5; 480], [0.25; 480]], "{routed}");
        assert_eq!(not, [[0.0; 480]; 2], "{routed}");
    }
}

#[test]
fn a_gate_moves_on_while_no_block_comes() {
    let mut rig = constant(true, 480);
    assert!(rig.engine.close_gate(One));
    rig.run += 480;
    assert!(rig.heard(480).iter().all(|s| *s == 0.0));
}

/// The looper was bypassed when its loop's way out changed: it was closed in
/// full sound, and comes back after the change, however soon.
#[test]
fn a_gate_closed_while_no_block_comes_opens_from_silence() {
    for gap in [64, 480, 48_000] {
        let mut rig = constant(true, 64);
        rig.run += gap;
        rig.engine.close_gate(One);
        rig.engine.open_gates();
        let up = rig.heard(960);
        assert!(largest_step(0.0, &up) <= 0.5 / FADE as f32 + 1e-6, "{gap}");
        assert!(up[FADE..].iter().all(|s| *s == 0.5), "{gap}");
    }
}
