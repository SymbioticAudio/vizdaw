//! The looper's real-time half: the loop engine, fed with what the block
//! says about the song, and the audio thread's ends of the store's queues.

use super::board::LooperView;
use super::store::Shared;
use crate::instance::AudioProcessor;
use crate::process::ProcessCtx;
use core_dsp::looper::{
    BlockFacts, Grid, LayerAudio, LengthSpec, LoadedLoop, LoopEngine, LoopId, LoopOut, LoopSource,
    LoopState, LoopView, Options, Out, Port, Press, SharedChunk, Shifts, TimedPress, Unit,
    meet_beats,
};
use core_engine::backend::{BlockInfo, StereoBuf};
use core_engine::graph::ProcessStatus;
use rtrb::{Consumer, Producer, PushError};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// The engine's run frame at the device's 0, to begin with, so that a loop
/// may have begun long before the device did.
const LEAD: u64 = 1 << 40;
/// The most presses given to the engine in one block. It holds 32.
const PRESSES_A_BLOCK: usize = 16;
/// The engine's holding buffer: a press cannot reach back further.
const HELD_SECONDS: f64 = 2.0;
/// The length of the blocks of silence.
const BLOCK: usize = 4_096;
/// Both loops.
pub(super) const BOTH: [LoopId; 2] = [LoopId::One, LoopId::Two];

/// The loop's place in a pair. // RT
pub(super) fn index(id: LoopId) -> usize {
    match id {
        LoopId::One => 0,
        LoopId::Two => 1,
    }
}

/// A loop's switches and level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Switches {
    pub reverse: bool,
    pub half: bool,
    /// A factor.
    pub level: f32,
}

impl Switches {
    /// As a new engine has them.
    pub const NEW: Switches = Switches {
        reverse: false,
        half: false,
        level: 1.0,
    };
}

/// What the store asks of the engine.
pub(super) enum Msg {
    Options(Options),
    Length(LoopId, LengthSpec),
    Switches(LoopId, Switches),
    /// Play the first `shown` of the loop's `layers` layers.
    Shown {
        id: LoopId,
        shown: u16,
        /// What the store takes the loop to be. If it is not, or has a layer
        /// the store was not told of, nothing is done.
        layers: u16,
        told: u32,
    },
    /// Play this in the loop's place.
    Load {
        id: LoopId,
        shown: u16,
        told: u32,
        /// It is the loop that is there, only its sound is new: whether it is
        /// on, and its distance, stay.
        same: bool,
        loop_: LoadedLoop,
    },
}

/// What comes back, in the order in which it happened.
pub(super) enum Back {
    Out(Out),
    /// The loop's [`Msg::Shown`] or [`Msg::Load`] was carried out.
    Applied(LoopId),
    /// It was not: the loop has changed, or records.
    Refused {
        id: LoopId,
        /// How many layers the loop has and shows, if the store has been told
        /// of them all.
        has: Option<(u16, u16)>,
    },
    /// The engine cannot play the loop of a [`Msg::Load`]; it went on with
    /// what it had.
    Rejected(LoopId),
    /// A loop let go of, to be freed.
    Old(LoadedLoop),
    /// A press emptied the loop.
    Emptied(LoopId),
    /// Which loops are on, after that or a loop's distance changed.
    On([bool; 2]),
}

/// A press on its way.
#[derive(Clone, Copy)]
pub(super) struct Pressed {
    pub press: Press,
    /// The host time at which it was made, 0 for now.
    pub at: u64,
    pub source: LoopSource,
}

/// The audio thread's ends of the queues.
pub(super) struct Ends {
    pub presses: Consumer<Pressed>,
    pub msgs: Consumer<Msg>,
    pub chunks: Consumer<SharedChunk>,
    pub layers: Consumer<LayerAudio>,
    pub back: Producer<Back>,
}

/// The ends as the engine sees them.
struct Rings<'a> {
    chunks: &'a mut Consumer<SharedChunk>,
    layers: &'a mut Consumer<LayerAudio>,
    back: &'a mut Producer<Back>,
    told: &'a mut [u32; 2],
    /// Whether something could not be sent.
    refused: bool,
}

impl Port for Rings<'_> {
    /// // RT
    fn chunk(&mut self) -> Option<SharedChunk> {
        self.chunks.pop().ok()
    }

    /// // RT
    fn layer(&mut self) -> Option<LayerAudio> {
        self.layers.pop().ok()
    }

    /// // RT
    fn send(&mut self, o: Out) -> Result<(), Out> {
        let done = match &o {
            Out::LayerDone { id, .. } => Some(*id),
            _ => None,
        };
        match self.back.push(Back::Out(o)) {
            Ok(()) => {
                if let Some(told) = done.and_then(|id| self.told.get_mut(index(id))) {
                    *told = told.wrapping_add(1);
                }
                Ok(())
            }
            Err(PushError::Full(Back::Out(o))) => {
                self.refused = true;
                Err(o)
            }
            // Not reached: what was pushed comes back. Never freed here.
            Err(PushError::Full(other)) => {
                std::mem::forget(other);
                Ok(())
            }
        }
    }
}

/// The engine and all that goes with it. It outlives the effect.
pub(super) struct Deck {
    pub ends: Ends,
    /// None until the effect first runs.
    pub engine: Option<LoopEngine>,
    pub rate: f64,
    switches: [Switches; 2],
    /// How many finished layers of each loop the store was told of.
    told: [u32; 2],
    /// Added to the device's run frames, so that the engine's never go back:
    /// a device that stops and starts counts from 0 again.
    lead: u64,
    /// The facts of the last block, and the engine's run frame after it.
    last: Option<(BlockFacts, u64)>,
    /// The engine ran on alone since then, or is a new one.
    apart: bool,
    /// The next block is the first after a restart or a long bypass: no press
    /// made before it starts anything.
    restarted: bool,
    /// Of those presses the ones that still count, for that block: Stop,
    /// Clear All, and each loop's own stop and Clear at most.
    kept: [Option<Press>; 6],
    /// Loops to start in the first block: how many frames ago their round
    /// began.
    resume: [Option<u64>; 2],
    /// Each loop's number of layers after the last block.
    layers: [u16; 2],
    /// Loops emptied by a press that the store must hear of.
    emptied: [bool; 2],
    /// What the store was last told is on, and where.
    on: [(bool, f64); 2],
    /// The store ended the takes while no block came, and none has since:
    /// the device's run frame after the last one. The loops of `resume` have
    /// gone on from there.
    pub paused: Option<u64>,
}

/// How much later than the song's own sound of that place what is played to
/// it gets here. The one place where this is worked out.
///
/// What the player hears has been through the whole graph. An input comes in
/// as late as the device has it, but behind the lead with which its strip
/// reads the song. A key is played as late as the device plays. // RT
fn shifts(info: &BlockInfo) -> Shifts {
    let frames = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    let graph = frames(info.graph_latency);
    Shifts {
        audio: info
            .input_delay
            .saturating_add(graph)
            .saturating_sub(frames(info.live_lead)),
        instrument: graph.saturating_add(i64::from(info.output_delay)),
    }
}

/// The place in the song that `info` says, at the engine's run frame `run`,
/// for an engine at `rate`. // RT
fn place(info: &BlockInfo, run: u64, rate: f64) -> BlockFacts {
    BlockFacts {
        run,
        playing: info.playing,
        beats: info.beats,
        bar_start_beats: info.bar_start_beats,
        grid: Grid {
            bpm: info.tempo_bpm,
            sample_rate: rate,
            quarters_per_beat: info.quarters_per_beat,
            beats_per_bar: info.beats_per_bar,
        },
        jumped: false,
        song_started: false,
        song_stopped: false,
        shift: Shifts::default(),
        arrival: info.arrival,
    }
}

/// Whether a loop takes in sound, or is about to. // RT
pub fn records(state: LoopState) -> bool {
    matches!(
        state,
        LoopState::Waiting | LoopState::Recording | LoopState::Finishing | LoopState::Overdubbing
    )
}

/// A loop that is empty.
fn no_loop() -> LoadedLoop {
    LoadedLoop {
        layers: Box::default(),
        len_beats: None,
        frames_exact: 0.0,
        bpm: 0.0,
        offset_beats: 0.0,
        on: false,
    }
}

/// A loop taken out of an engine, and how it was playing.
pub(super) struct Taken {
    pub loop_: LoadedLoop,
    pub shown: u16,
    /// If it plays, how far into its round it was when the effect stopped,
    /// from 0 to 1.
    pub playing: Option<f64>,
}

impl Deck {
    /// A deck with no engine yet.
    pub fn new(ends: Ends) -> Deck {
        Deck {
            ends,
            engine: None,
            rate: 0.0,
            switches: [Switches::NEW; 2],
            told: [0; 2],
            lead: LEAD,
            last: None,
            apart: true,
            restarted: false,
            kept: [None; 6],
            resume: [None; 2],
            layers: [0; 2],
            emptied: [false; 2],
            on: [(false, 0.0); 2],
            paused: None,
        }
    }

    /// The effect has stopped, or no block came for long. Presses that waited
    /// for their time go, but for a Stop or a Clear. // RT
    pub fn stop(&mut self) {
        while let Some(press) = self.engine.as_mut().and_then(LoopEngine::take_press) {
            keep(&mut self.kept, press);
        }
        self.restarted = self.last.is_some();
    }

    /// Both loops are heard again, should a gate be closed. // RT
    pub fn open_gates(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.open_gates();
        }
    }

    /// The song stopped while no block came: it starts with its next Play.
    pub fn song_stopped(&mut self) {
        if let Some((facts, _)) = &mut self.last {
            facts.playing = false;
        }
    }

    /// Whether a loop takes in sound, or is about to.
    pub fn records(&self) -> bool {
        let engine = self.engine.as_ref();
        engine.is_some_and(|e| BOTH.iter().any(|id| records(e.view(*id).state)))
    }

    /// The device's run frame after the last block.
    pub fn stopped_at(&self) -> Option<u64> {
        if self.apart {
            return self.paused;
        }
        let (_, next) = self.last?;
        next.checked_sub(self.lead)
    }

    /// Runs the engine on with a block of silence. Whether something could
    /// not be sent.
    fn silence(&mut self, facts: &BlockFacts) -> bool {
        let Some(engine) = &mut self.engine else {
            return false;
        };
        let mut rings = Rings {
            chunks: &mut self.ends.chunks,
            layers: &mut self.ends.layers,
            back: &mut self.ends.back,
            told: &mut self.told,
            refused: false,
        };
        engine.process(&mut [0.0; BLOCK], &mut [0.0; BLOCK], facts, &mut rings);
        rings.refused
    }

    /// Carries out the presses that wait, as the first block after a restart
    /// would: a Stop or a Clear, and no other. To be called when all
    /// recordings are over ([`Deck::settle`]). Returns how many frames that
    /// took. Not for the audio thread.
    pub fn carry_out(&mut self, shared: &Shared, serve: &mut dyn FnMut()) -> u64 {
        let mut presses = 0;
        while let Ok(p) = self.ends.presses.pop() {
            keep(&mut self.kept, p.press);
            presses += 1;
        }
        let mut took = 0;
        let some = self.kept.iter().any(Option::is_some);
        match (&mut self.engine, self.last) {
            (Some(engine), Some((mut facts, mut run))) if some => {
                for (id, resume) in BOTH.into_iter().zip(&mut self.resume) {
                    if let Some(ago) = resume.take() {
                        engine.resume(id, ago);
                    }
                }
                for press in self.kept.iter_mut().filter_map(Option::take) {
                    engine.press(TimedPress {
                        press,
                        run,
                        // It records nothing.
                        source: LoopSource::Playback,
                    });
                }
                (facts.jumped, facts.song_started, facts.song_stopped) = (false, false, false);
                let quarter = facts.grid.frames_per_beat() / facts.grid.quarters_per_beat;
                // Once, or as often as the queue is full.
                for _ in 0..1_000 {
                    if quarter > 0.0 && facts.playing {
                        facts.beats += run.saturating_sub(facts.run) as f64 / quarter;
                    }
                    facts.run = run;
                    let refused = self.silence(&facts);
                    run += BLOCK as u64;
                    took += BLOCK as u64;
                    if let Some(views) = self.views() {
                        self.tell(&views, refused);
                    }
                    serve();
                    if !refused {
                        break;
                    }
                }
                self.last = Some((facts, run));
            }
            // They are for the first block that ever comes.
            (_, None) => self.restarted |= some,
            _ => {}
        }
        shared.taken.fetch_add(presses, Ordering::Release);
        took
    }

    fn views(&self) -> Option<[LoopView; 2]> {
        let engine = self.engine.as_ref()?;
        Some(BOTH.map(|id| engine.view(id)))
    }

    /// Writes what the loops do to the board, while no block does it.
    pub fn show_on(&self, shared: &Shared) {
        if let (Some(views), Some((facts, _))) = (self.views(), &self.last) {
            shared.board.write(&look(views, facts.grid.bpm));
        }
    }

    /// Runs the engine on with silence until all recordings are over and all
    /// layers handed out. `serve` is called again and again to empty the
    /// queue. Returns how many frames that took. Not for the audio thread.
    pub fn settle(&mut self, serve: &mut dyn FnMut()) -> u64 {
        let Some((mut facts, next)) = self.last.filter(|_| self.engine.is_some()) else {
            return 0;
        };
        if self.apart {
            // It has not run since it was settled, or made.
            return 0;
        }
        let quarter = facts.grid.frames_per_beat() / facts.grid.quarters_per_beat;
        let (from, start) = (facts.run, facts.beats);
        // A gap of more than a second ends what records. What came in before
        // it is written and handed out within two.
        let mut run = next + (1.5 * self.rate) as u64;
        let most = run + (10.0 * self.rate) as u64;
        facts.jumped = false;
        facts.song_started = false;
        facts.song_stopped = false;
        let mut goes_on = true;
        while goes_on && run < most {
            facts.run = run;
            if quarter > 0.0 && facts.playing {
                facts.beats = start + (run - from) as f64 / quarter;
            }
            let refused = self.silence(&facts);
            let busy = |e: &LoopEngine| BOTH.iter().any(|id| is_busy(e, *id));
            goes_on = refused || self.engine.as_ref().is_some_and(busy);
            run += BLOCK as u64;
            serve();
        }
        self.apart = true;
        self.last = Some((facts, run));
        run - next
    }

    /// Takes the loops out of the engine, `passed` frames after the effect
    /// stopped. Not for the audio thread.
    pub fn take_loops(&mut self, passed: u64) -> [Option<Taken>; 2] {
        BOTH.map(|id| {
            let engine = self.engine.as_mut()?;
            let view = engine.view(id);
            let loop_ = engine.load(id, no_loop()).ok()?;
            let len = loop_.frames_exact * self.sounding(id);
            // One that the last change of rate left to be started has still
            // to be.
            let waits = self.resume.get_mut(index(id)).and_then(Option::take);
            let playing = match waits {
                _ if len <= 0.0 => None,
                Some(ago) => Some(ago as f64 / len),
                None => (view.state == LoopState::Playing)
                    .then(|| (f64::from(view.position) - passed as f64 / len).rem_euclid(1.0)),
            };
            Some(Taken {
                loop_,
                shown: view.shown,
                playing,
            })
        })
    }

    /// How many times its plain length a loop sounds.
    fn sounding(&self, id: LoopId) -> f64 {
        let half = self.switches.get(index(id)).is_some_and(|s| s.half);
        if half { 2.0 } else { 1.0 }
    }

    /// Puts a new engine in, with these loops. What was let go of is
    /// returned. Not for the audio thread.
    pub fn replace(
        &mut self,
        rate: f64,
        settings: &Settings,
        loops: [Option<Taken>; 2],
    ) -> Option<LoopEngine> {
        let mut engine = LoopEngine::new(rate);
        engine.set_options(settings.options);
        self.switches = settings.switches;
        for ((id, taken), (spec, s)) in BOTH
            .into_iter()
            .zip(loops)
            .zip(settings.lengths.into_iter().zip(settings.switches))
        {
            engine.set_length(id, spec);
            engine.set(id, s.reverse, s.half, s.level, 0);
            let Some(Taken {
                loop_,
                shown,
                playing,
            }) = taken
            else {
                continue;
            };
            let len = loop_.frames_exact * self.sounding(id);
            drop(engine.load(id, loop_));
            engine.set(id, s.reverse, s.half, s.level, shown);
            if let Some(resume) = self.resume.get_mut(index(id)) {
                *resume = playing.map(|part| (part * len).round() as u64);
            }
        }
        self.rate = rate;
        self.told = [0; 2];
        self.emptied = [false; 2];
        // Only whether the song played still holds.
        self.lead = LEAD;
        self.last = self.last.map(|(facts, _)| (facts, 0));
        self.apart = true;
        self.paused = None;
        let views = BOTH.map(|id| engine.view(id));
        self.layers = views.map(|v| v.layers);
        self.on = views.map(|v| (v.on, v.offset_beats));
        self.engine.replace(engine)
    }

    /// Plays one block: a loop with a buffer in `outs` goes there. False: there
    /// is no engine, and nothing was written. // RT
    fn play(
        &mut self,
        (l, r): (&mut [f32], &mut [f32]),
        outs: [Option<LoopOut<'_>>; 2],
        info: &BlockInfo,
        shared: &Shared,
    ) -> bool {
        let (played, next) = self.last.map_or((false, 0), |(f, next)| (f.playing, next));
        let mut run = info.run.saturating_add(self.lead);
        let apart = std::mem::take(&mut self.apart);
        let paused = self.paused.take();
        let missed = paused.map_or(0, |at| info.run.saturating_sub(at));
        let mut follows = run == next && !apart;
        if run < next {
            // The device counts from the start again: this comes next.
            self.lead = self.lead.saturating_add(next - run);
            run = next;
            follows = false;
        }
        let end = run.saturating_add(l.len().min(r.len()) as u64);
        let facts = BlockFacts {
            // What the song did in blocks that did not come here is not
            // known.
            jumped: info.jumped || !follows,
            song_started: info.playing && !played,
            song_stopped: !info.playing && played,
            shift: shifts(info),
            ..place(info, run, self.rate)
        };
        if self.engine.as_ref().is_some_and(|e| e.ends_takes(run)) {
            // Bypassed for long: as after a restart.
            self.stop();
        }
        self.last = Some((facts, end));
        self.take_messages();
        let Some(engine) = &mut self.engine else {
            return false;
        };
        if let Some(from) = shared.from.get().filter(|_| facts.song_started) {
            let ahead = from.frame.saturating_sub(info.frame);
            let past = info.frame.saturating_sub(from.frame);
            let run = run.saturating_add(ahead).saturating_sub(past);
            engine.start_from(&BlockFacts {
                arrival: info.arrival,
                ..place(from, run, self.rate)
            });
        }
        for (id, resume) in BOTH.into_iter().zip(&mut self.resume) {
            if let Some(ago) = resume.take() {
                // Not by its button: the song may have emptied it since, and
                // that would record.
                engine.resume(id, ago.saturating_add(missed));
            }
        }
        let mut pressed = 0;
        if std::mem::take(&mut self.restarted) {
            pressed = self.ends.presses.slots();
            for _ in 0..pressed {
                if let Ok(p) = self.ends.presses.pop() {
                    keep(&mut self.kept, p.press);
                }
            }
            for press in self.kept.iter_mut().filter_map(Option::take) {
                engine.press(TimedPress {
                    press,
                    run,
                    // It records nothing.
                    source: LoopSource::Playback,
                });
            }
        }
        for _ in 0..PRESSES_A_BLOCK {
            let Ok(Pressed { press, at, source }) = self.ends.presses.pop() else {
                break;
            };
            pressed += 1;
            if is_dead(press, engine, shared) {
                continue;
            }
            // What was heard then had come by here before.
            let since = info.graph_latency.saturating_sub(info.arrival);
            let run = press_run(run, at, info.host_time_ns, self.rate, since);
            engine.press(TimedPress { press, run, source });
        }
        let mut rings = Rings {
            chunks: &mut self.ends.chunks,
            layers: &mut self.ends.layers,
            back: &mut self.ends.back,
            told: &mut self.told,
            refused: false,
        };
        engine.process_split(l, r, &facts, &mut rings, outs);
        if engine.take_limited() {
            shared.limited.store(true, Ordering::Relaxed);
        }
        let refused = rings.refused;
        let views = BOTH.map(|id| engine.view(id));
        let due = BOTH.map(|id| {
            // An overdub that goes on makes a layer of each round.
            refused || (engine.unannounced(id) && !records(engine.view(id).state))
        });
        let busy = BOTH.map(|id| refused || is_busy(engine, id));
        self.tell(&views, refused);
        let view = look(views, info.tempo_bpm);
        shared.board.write(&view);
        let flags = shared.busy.iter().chain(&shared.due);
        for (to, busy) in flags.zip(busy.into_iter().chain(due)) {
            to.store(busy, Ordering::Release);
        }
        shared.blocks.fetch_add(1, Ordering::Relaxed);
        shared.fresh.store(false, Ordering::Release);
        // After `busy`: once a press counts as taken, what it does shows.
        shared.taken.fetch_add(pressed as u32, Ordering::Release);
        true
    }

    /// Tells the store what presses did to the loops. // RT
    fn tell(&mut self, views: &[LoopView; 2], refused: bool) {
        let before = self.layers.iter().zip(&mut self.emptied);
        for (view, (layers, emptied)) in views.iter().zip(before) {
            // With a new layer since, the store hears of that instead.
            *emptied = view.layers == 0 && (*emptied || *layers > 0);
        }
        self.layers = views.each_ref().map(|v| v.layers);
        if refused {
            // Layers of a loop that is empty now are still to go first.
            return;
        }
        for (id, emptied) in BOTH.into_iter().zip(&mut self.emptied) {
            if *emptied && self.ends.back.push(Back::Emptied(id)).is_ok() {
                *emptied = false;
            }
        }
        let on = views.each_ref().map(|v| (v.on, v.offset_beats));
        if on != self.on && self.ends.back.push(Back::On(on.map(|(on, _)| on))).is_ok() {
            self.on = on;
        }
    }

    /// Does what the store asks. // RT
    fn take_messages(&mut self) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        // One message sends two at most.
        while self.ends.back.slots() >= 2 {
            let Ok(msg) = self.ends.msgs.pop() else {
                break;
            };
            let answer = match msg {
                Msg::Options(o) => {
                    engine.set_options(o);
                    continue;
                }
                Msg::Length(id, spec) => {
                    engine.set_length(id, spec);
                    continue;
                }
                Msg::Switches(id, s) => {
                    engine.set(id, s.reverse, s.half, s.level, engine.view(id).shown);
                    if let Some(to) = self.switches.get_mut(index(id)) {
                        *to = s;
                    }
                    continue;
                }
                Msg::Shown {
                    id,
                    shown,
                    layers,
                    told,
                } => {
                    let has = has(&self.told, engine, id, told);
                    if has.is_some_and(|(has, _)| has == layers) {
                        show(engine, id, &self.switches, shown);
                        Back::Applied(id)
                    } else {
                        Back::Refused { id, has }
                    }
                }
                Msg::Load {
                    id,
                    shown,
                    told,
                    same,
                    mut loop_,
                } => {
                    let has = has(&self.told, engine, id, told);
                    if same {
                        let view = engine.view(id);
                        loop_.on = view.on;
                        loop_.offset_beats = view.offset_beats;
                    }
                    let (old, answer) = if has.is_none() || records(engine.view(id).state) {
                        (loop_, Back::Refused { id, has: None })
                    } else {
                        match engine.load(id, loop_) {
                            Ok(old) => (old, Back::Applied(id)),
                            Err(same) => (same, Back::Rejected(id)),
                        }
                    };
                    if let Back::Applied(_) = answer {
                        show(engine, id, &self.switches, shown);
                        let view = engine.view(id);
                        if let Some(layers) = self.layers.get_mut(index(id)) {
                            *layers = view.layers;
                        }
                        if let Some(on) = self.on.get_mut(index(id)) {
                            *on = (view.on, view.offset_beats);
                        }
                        if let Some(emptied) = self.emptied.get_mut(index(id)) {
                            *emptied = false;
                        }
                    }
                    if let Err(PushError::Full(old)) = self.ends.back.push(Back::Old(old)) {
                        // Not reached: there was room for two.
                        std::mem::forget(old);
                    }
                    answer
                }
            };
            // There was room, and this holds no memory.
            let _ = self.ends.back.push(answer);
        }
    }
}

/// How many layers the loop has and shows, if the store, having heard of
/// `heard` layers, knows them all. // RT
fn has(told: &[u32; 2], engine: &LoopEngine, id: LoopId, heard: u32) -> Option<(u16, u16)> {
    let all = told.get(index(id)) == Some(&heard) && !engine.unannounced(id);
    let view = engine.view(id);
    all.then_some((view.layers, view.shown))
}

/// Whether the loop records, or has a layer the store has not heard of. // RT
fn is_busy(engine: &LoopEngine, id: LoopId) -> bool {
    records(engine.view(id).state) || engine.unannounced(id)
}

/// Takes note of a press made before a restart, if it still counts: a stop or
/// a Clear. One of each is enough. // RT
fn keep(kept: &mut [Option<Press>; 6], press: Press) {
    let counts = matches!(
        press,
        Press::Stop | Press::StopLoop(_) | Press::Clear(_) | Press::ClearAll
    );
    if counts && !kept.contains(&Some(press)) {
        if let Some(place) = kept.iter_mut().find(|k| k.is_none()) {
            *place = Some(press);
        }
    }
}

/// Whether `press` is a button of a loop that is not ready yet. One that
/// ends a recording is not. // RT
fn is_dead(press: Press, engine: &LoopEngine, shared: &Shared) -> bool {
    let (Press::Loop(id) | Press::Clear(id)) = press else {
        return false;
    };
    let loading = shared.loading.get(index(id));
    loading.is_some_and(|l| l.load(Ordering::Relaxed)) && !records(engine.view(id).state)
}

/// Has the first `shown` layers sound, and leaves the rest as it is. // RT
fn show(engine: &mut LoopEngine, id: LoopId, switches: &[Switches; 2], shown: u16) {
    if let Some(s) = switches.get(index(id)) {
        engine.set(id, s.reverse, s.half, s.level, shown);
    }
}

/// The run frame of a press made at host time `at`, in a block whose first
/// frame is run frame `run` and is heard at `heard`, `since` frames after it
/// came by here. One without a time answers what is heard now. // RT
fn press_run(run: u64, at: u64, heard: u64, rate: f64, since: u64) -> u64 {
    let later = if at == 0 || heard == 0 {
        0.0
    } else if at >= heard {
        (at - heard) as f64
    } else {
        -((heard - at) as f64)
    };
    let most = HELD_SECONDS * rate;
    let frames = (later * 1e-9 * rate - since as f64)
        .round()
        .clamp(-most, most);
    run.saturating_add_signed(frames as i64)
}

/// The loops as the panel shows them, at the song's tempo `bpm`. // RT
fn look(loops: [LoopView; 2], bpm: f64) -> LooperView {
    let out_of_tempo = loops.each_ref().map(|v| {
        // As the engine compares them.
        v.layers > 0 && v.len_beats.is_some() && (v.bpm - bpm).abs() > 1e-6 * v.bpm
    });
    let [one, two] = &loops;
    let beats = |v: &LoopView, out: bool| v.len_beats.filter(|_| v.layers > 0 && !out);
    let [out_one, out_two] = out_of_tempo;
    LooperView {
        meet_beats: meet_beats(beats(one, out_one), beats(two, out_two)),
        out_of_tempo,
        loops,
        loading: [false; 2],
    }
}

/// The engine's settings as the store last asked for them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Settings {
    pub options: Options,
    pub lengths: [LengthSpec; 2],
    pub switches: [Switches; 2],
}

impl Settings {
    /// As a new engine has them.
    pub const NEW: Settings = Settings {
        options: Options {
            take_turns: false,
            stop_at: core_dsp::looper::StopAt::Now,
            with_song: true,
        },
        lengths: [LengthSpec {
            unit: Unit::Bars,
            count: 0,
        }; 2],
        switches: [Switches::NEW; 2],
    };
}

/// The running looper. It takes the engine out of its place for each block;
/// while the store has it out, the sound passes as it is.
pub(super) struct LooperProcessor {
    pub shared: Arc<Shared>,
    /// Whether the engine is this processor's: not while another one of the
    /// store still has it.
    pub plays: bool,
    /// A buffer for each loop, for the largest block.
    ports: [StereoBuf; 2],
    /// Which of them the graph takes: bit 0 is Loop 1.
    mask: u8,
    /// How many frames each holds of the block just played.
    filled: [usize; 2],
    /// The gates are to open with the next block.
    opens: bool,
}

impl LooperProcessor {
    /// For blocks of up to `max_frames`. Allocates.
    pub fn new(shared: Arc<Shared>, plays: bool, max_frames: u32) -> LooperProcessor {
        LooperProcessor {
            shared,
            plays,
            ports: [StereoBuf::new(max_frames), StereoBuf::new(max_frames)],
            mask: 0,
            filled: [0; 2],
            opens: false,
        }
    }

    /// Does `f` with the engine. None: it is not this processor's, or the
    /// store has it out. // RT
    fn with_deck<T>(shared: &Shared, plays: bool, f: impl FnOnce(&mut Deck) -> T) -> Option<T> {
        if !plays {
            return None;
        }
        let mut deck = shared.deck.pop()?;
        let done = f(&mut deck);
        if let Err(deck) = shared.deck.push(deck) {
            // Not reached: there is one engine, and its place is free. Never
            // freed here.
            std::mem::forget(deck);
        }
        Some(done)
    }
}

/// The first `n` frames of `port`. // RT
fn own_out(port: &mut StereoBuf, n: usize) -> LoopOut<'_> {
    LoopOut {
        left: port.left.get_mut(..n).unwrap_or_default(),
        right: port.right.get_mut(..n).unwrap_or_default(),
    }
}

impl AudioProcessor for LooperProcessor {
    /// // RT
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus {
        let n = ctx.frames as usize;
        for (k, out) in ctx.outputs.iter_mut().take(2).enumerate() {
            let src = ctx.input.get(k).or_else(|| ctx.input.first());
            match (out.get_mut(..n), src.and_then(|s| s.get(..n))) {
                (Some(d), Some(s)) => d.copy_from_slice(s),
                (Some(d), None) => d.fill(0.0),
                _ => {}
            }
        }
        self.filled = [0; 2];
        let [l, r, ..] = &mut *ctx.outputs else {
            return ProcessStatus::Ok;
        };
        let (Some(l), Some(r)) = (l.get_mut(..n), r.get_mut(..n)) else {
            return ProcessStatus::Ok;
        };
        // The host's blocks are no longer than it said.
        let [one, two] = &mut self.ports;
        let own = n.min(one.left.len());
        let routed = [self.mask & 1 != 0, self.mask & 2 != 0];
        let out = |port, routed: bool| routed.then(|| own_out(port, own));
        let outs = [out(one, routed[0]), out(two, routed[1])];
        let played = Self::with_deck(&self.shared, self.plays, |deck| {
            if std::mem::take(&mut self.opens) {
                deck.open_gates();
            }
            deck.play((l, r), outs, ctx.transport, &self.shared)
        });
        if played == Some(true) {
            self.filled = routed.map(|on| if on { own } else { 0 });
        }
        ProcessStatus::Ok
    }

    /// // RT
    fn set_ports(&mut self, mask: u8) {
        self.mask = mask;
        // What they hold is of the block before.
        self.filled = [0; 2];
    }

    /// // RT
    fn read_port(&mut self, port: u16, out: &mut StereoBuf, frames: usize) -> bool {
        let k = usize::from(port);
        let (Some(from), Some(&filled)) = (self.ports.get(k), self.filled.get(k)) else {
            return false;
        };
        if filled == 0 {
            return false;
        }
        for (to, from) in [(&mut out.left, &from.left), (&mut out.right, &from.right)] {
            let from = from.iter().take(filled).chain(std::iter::repeat(&0.0));
            for (to, s) in to.iter_mut().take(frames).zip(from) {
                *to = *s;
            }
        }
        true
    }

    /// // RT
    fn close_port(&mut self, port: u16) -> bool {
        let Some(id) = BOTH.get(usize::from(port)).copied() else {
            return false;
        };
        let opens = &mut self.opens;
        let closes = Self::with_deck(&self.shared, self.plays, |deck| {
            if std::mem::take(opens) {
                deck.open_gates();
            }
            deck.engine.as_mut().is_some_and(|e| e.close_gate(id))
        });
        closes == Some(true)
    }

    /// With the next block: the store may have the engine out now. // RT
    fn open_ports(&mut self) {
        self.opens = true;
    }

    /// Nothing to clear: no recorded loop is lost by a reset. // RT
    fn reset(&mut self) {}

    fn needs_exact_wraps(&self) -> bool {
        true
    }
}

impl Drop for LooperProcessor {
    fn drop(&mut self) {
        if self.plays {
            self.shared.park();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LayerSound, LoopStore};
    use super::*;
    use crate::process::ParamOut;
    use core_dsp::looper::LayerPcm;
    use core_model::ids::{MediaId, SeqId};
    use core_model::looper::{LoopLayer, LoopSet};

    /// A processor whose Loop 1 is 0.5 all the time on the left and -0.25 on
    /// the right, and starts with the song.
    fn constant() -> (LoopStore, LooperProcessor) {
        let store = LoopStore::new();
        let mut set = LoopSet::new(SeqId(0));
        let row = &mut set.loops[0];
        (row.beats, row.frames_exact) = (Some(2), 48_000.0);
        (row.rate, row.bpm, row.on, row.shown) = (48_000.0, 120.0, true, 1);
        row.layers.push_back(LoopLayer {
            media: MediaId(1),
            speed: 1.0,
            reversed: false,
        });
        let pcm = Arc::new(LayerPcm {
            left: vec![0.5; 48_000],
            right: vec![-0.25; 48_000],
            rate: 48_000.0,
        });
        store.show(&set, &|_| Some(LayerSound::new(&pcm)));
        assert!(store.start(48_000.0));
        while store.is_converting() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let looper = LooperProcessor::new(store.shared(), true, 480);
        (store, looper)
    }

    /// Plays block `k`, silent, and reads Loop 1's port: its left side.
    fn block(p: &mut LooperProcessor, k: u64) -> Option<Vec<f32>> {
        let silent = || vec![vec![0.0f32; 480].into_boxed_slice(); 2];
        let (mut input, mut outputs) = (silent(), silent());
        let info = BlockInfo {
            playing: true,
            run: k * 480,
            beats: k as f64 * 0.02,
            ..BlockInfo::default()
        };
        p.process(&mut ProcessCtx {
            frames: 480,
            input: &mut input,
            sidechain: &mut [],
            outputs: &mut outputs,
            events: &[],
            params_in: &[],
            params_out: &mut ParamOut::default(),
            transport: &info,
            sidechain_routed: false,
        });
        assert!(outputs.iter().all(|o| o.iter().all(|s| *s == 0.0)));
        let mut buf = StereoBuf::new(480);
        let some = p.read_port(0, &mut buf, 480);
        for (l, r) in buf.left.iter().zip(&buf.right) {
            assert!((l + 2.0 * r).abs() < 1e-6, "{l} and {r}");
        }
        some.then(|| buf.left.to_vec())
    }

    #[test]
    fn a_deck_without_an_engine_hands_out_silence() {
        let (_store, mut p) = constant();
        p.set_ports(0b01);
        for k in 0..5 {
            block(&mut p, k);
        }
        let mut deck = p.shared.deck.pop().unwrap();
        let engine = deck.engine.take();
        assert!(p.shared.deck.push(deck).is_ok());
        assert_eq!(block(&mut p, 5), None);
        assert!(!p.close_port(0));
        let mut deck = p.shared.deck.pop().unwrap();
        deck.engine = engine;
        assert!(p.shared.deck.push(deck).is_ok());
        assert!(block(&mut p, 6).is_some());
    }

    #[test]
    fn a_close_right_after_an_open_closes() {
        let (_store, mut p) = constant();
        p.set_ports(0b01);
        for k in 0..5 {
            block(&mut p, k);
        }
        assert!(p.close_port(0));
        block(&mut p, 5);
        assert_eq!(block(&mut p, 6), Some(vec![0.0; 480]));
        // No block between the two.
        p.open_ports();
        p.close_port(0);
        for k in 7..10 {
            assert_eq!(block(&mut p, k), Some(vec![0.0; 480]));
        }
        p.open_ports();
        block(&mut p, 10);
        assert_eq!(block(&mut p, 11), Some(vec![0.5; 480]));
    }

    #[test]
    fn while_the_store_has_the_engine_a_port_is_silent_and_an_opening_waits() {
        let (_store, mut p) = constant();
        // Only given when it changes: a block still never comes twice.
        p.set_ports(0b01);
        for k in 0..5 {
            block(&mut p, k);
        }
        assert_eq!(block(&mut p, 5), Some(vec![0.5; 480]));
        let deck = p.shared.deck.pop().unwrap();
        assert_eq!(block(&mut p, 6), None);
        assert!(!p.close_port(0));
        assert!(p.shared.deck.push(deck).is_ok());
        assert_eq!(block(&mut p, 7), Some(vec![0.5; 480]));
        // Closed, and opened while the engine is out.
        assert!(p.close_port(0));
        block(&mut p, 8);
        assert_eq!(block(&mut p, 9), Some(vec![0.0; 480]));
        let deck = p.shared.deck.pop().unwrap();
        p.open_ports();
        assert_eq!(block(&mut p, 10), None);
        assert!(p.shared.deck.push(deck).is_ok());
        block(&mut p, 11);
        assert_eq!(block(&mut p, 12), Some(vec![0.5; 480]));
        // An effect without the engine leaves it where it is.
        let mut other = LooperProcessor::new(Arc::clone(&p.shared), false, 480);
        other.set_ports(0b01);
        assert_eq!(block(&mut other, 13), None);
        assert!(!other.close_port(0));
        assert!(block(&mut p, 13).is_some());
    }

    #[test]
    fn a_press_is_placed_by_its_host_time() {
        let at = |ns| press_run(1_000_000, ns, 5_000_000_000, 48_000.0, 0);
        assert_eq!(at(5_000_000_000), 1_000_000);
        assert_eq!(at(4_990_000_000), 1_000_000 - 480);
        assert_eq!(at(5_010_000_000), 1_000_000 + 480);
        // Not from before the held input, and not lost in the future.
        assert_eq!(at(1), 1_000_000 - 96_000);
        assert_eq!(at(u64::MAX), 1_000_000 + 96_000);
        // Without a time it is made now.
        assert_eq!(at(0), 1_000_000);
        assert_eq!(press_run(7, 3, 0, 48_000.0, 0), 7);
        assert_eq!(press_run(1_000, 0, 5_000_000_000, 48_000.0, 512), 488);
        // What is heard came by here 512 frames before.
        let heard = 5_000_000_000;
        assert_eq!(press_run(1_000, heard, heard, 48_000.0, 512), 488);
    }
}
