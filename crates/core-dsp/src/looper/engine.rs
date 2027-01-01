//! The loop engine (looper design, "Timing" and "How it is built"): takes
//! blocks of audio with facts about the song, carries out what the button
//! rules say (in `acts`), and keeps both loops in time.
//!
//! Everything hangs on the run frame, a count that never stops. A block is
//! worked through in pieces that end wherever something happens, so the
//! same presses give the same samples at every block size. A press acts at
//! its own run frame. If it comes in late, what it starts or ends still
//! lies where it was pressed; only what was already heard stays as it was.
//!
//! All but [`LoopEngine::new`] runs on the audio thread: a function marked
//! `// RT` never allocates, frees, locks or panics.

mod acts;

use super::capture::Progress;
use super::clock::{Grid, LengthSpec, Unit};
use super::memory::Holding;
use super::outbox::Outbox;
use super::place::{FAR, Rounds};
use super::playback::{Ending, PIECE, Scratch};
use super::port::{BlockFacts, LoadedLoop, LoopSource, LoopView, Out, Port, Shifts, TimedPress};
use super::rules::{LoopId, LoopState, Options, Press, Rules, StopAt};
use super::song::{Section, SongClock};
use super::tape::{Tape, Work};

/// How many presses can wait.
const PRESSES: usize = 32;
/// Every join: the fade out of the old sound and in of the new.
const FADE_SECONDS: f64 = 0.005;
/// How late a press may come and still change a layer that is finished. A
/// layer is handed out only after that.
const SETTLE_SECONDS: f64 = 0.5;
/// The shortest loop.
const SHORTEST_SECONDS: f64 = 0.020;
/// A shift smaller than this waits for the round's end.
const SMALL_SHIFT_SECONDS: f64 = 0.001;
/// After a gap longer than this between blocks, recording is over.
const LONG_GAP_SECONDS: f64 = 1.0;
/// The join of a held sound.
const LONG_SECONDS: f64 = 0.100;
/// An overdub ended this shortly after a round began was to end with the
/// round before.
const LATE_FOOT_SECONDS: f64 = 0.100;
/// The most the input may come late.
const MOST_SHIFT_SECONDS: f64 = 1.0;

/// Both loops.
const BOTH: [LoopId; 2] = [LoopId::One, LoopId::Two];

/// A first layer on its way, from its press until it plays.
#[derive(Debug, Clone, Copy)]
struct Take {
    /// Its first run frame.
    start: i64,
    /// The run frame at which it ends by itself.
    set_end: Option<i64>,
    /// The run frame at which it ends, once known.
    end: Option<i64>,
    then_play: bool,
    spec: LengthSpec,
    grid: Grid,
    /// The frames in a beat; 0 for a free loop.
    beat: f64,
    /// The beats in a bar or a beat, whichever it is counted in.
    unit: u32,
    /// Its distance from the origin, in quarter notes.
    offset_beats: f64,
    /// The song jumped meanwhile: find the beat again before it plays.
    jumped: bool,
    /// How much later the song has come by since it started: its loop plays
    /// so much later. What is recorded stays as it is.
    late: i64,
}

/// What the song did.
#[derive(Debug, Clone, Copy)]
enum Done {
    Press(Press),
    Jump,
}

/// A loop's own way out: a buffer for each side, as long as the block.
#[derive(Debug)]
pub struct LoopOut<'a> {
    /// The left side.
    pub left: &'a mut [f32],
    /// The right side.
    pub right: &'a mut [f32],
}

/// Records, layers and plays two loops.
pub struct LoopEngine {
    /// Lengths in frames.
    fade: i64,
    shortest: i64,
    small_shift: i64,
    long_gap: i64,
    most_shift: i64,
    rules: Rules,
    options: Options,
    clock: SongClock,
    holding: Holding,
    out: Outbox,
    scratch: Box<Scratch>,
    one: Tape,
    two: Tape,
    takes: [Option<Take>; 2],
    specs: [LengthSpec; 2],
    /// The presses not yet carried out, in no order.
    presses: [Option<TimedPress>; PRESSES],
    /// Loops to play on in the next block: how long ago their round began.
    resume: [Option<u64>; 2],
    /// The song's own Stops and Plays that have not come by yet, in order,
    /// each with its run frame.
    song: [Option<(Press, i64)>; 4],
    /// The last of them that were carried out, and of the song's jumps,
    /// oldest first, for a press made before them that is still to come in.
    song_done: [Option<(Done, i64)>; 4],
    /// The place the next Play counts as started from, and its run frame.
    from: Option<(i64, Section)>,
    /// Whether that is where the song did start, and not one it was given.
    from_song: bool,
    /// Whether a block has come.
    seen: bool,
    /// The run frame that sounds next.
    now: i64,
    /// What is added to the host's run frames, should they ever go back.
    skew: i64,
    shifts: Shifts,
    /// The one for the press that is carried out.
    shift: i64,
    /// Whether that is less than it should be, and whether one was so when a
    /// recording or an overdub started.
    cut: bool,
    limited: bool,
    /// How many frames later the song comes by here.
    arrival: i64,
    /// The run frame of the bar line that both loops' distances are from.
    origin: f64,
    full: [bool; 2],
    /// What the host was last told had changed.
    told: [Option<LoopView>; 2],
}

/// The loop's place in a pair. // RT
fn index(id: LoopId) -> usize {
    match id {
        LoopId::One => 0,
        LoopId::Two => 1,
    }
}

/// The loop's own of a pair. // RT
fn of<T>(pair: &mut [T; 2], id: LoopId) -> &mut T {
    let [one, two] = pair;
    match id {
        LoopId::One => one,
        LoopId::Two => two,
    }
}

impl LoopEngine {
    /// Two empty loops, for blocks of any length: they are worked through in
    /// pieces. Allocates: not for the audio thread.
    pub fn new(sample_rate: f64) -> LoopEngine {
        let rate = if sample_rate.is_finite() && sample_rate >= 1.0 {
            sample_rate.min(768_000.0)
        } else {
            48_000.0
        };
        let frames = |seconds: f64| ((rate * seconds).round() as i64).max(1);
        let fade = frames(FADE_SECONDS);
        let settle = frames(SETTLE_SECONDS);
        let long = frames(LONG_SECONDS);
        let late_foot = frames(LATE_FOOT_SECONDS);
        let options = Options {
            take_turns: false,
            stop_at: StopAt::Now,
            with_song: true,
        };
        let auto_bars = LengthSpec {
            unit: Unit::Bars,
            count: 0,
        };
        LoopEngine {
            fade,
            shortest: frames(SHORTEST_SECONDS).max(4 * fade),
            small_shift: frames(SMALL_SHIFT_SECONDS),
            long_gap: frames(LONG_GAP_SECONDS),
            most_shift: frames(MOST_SHIFT_SECONDS),
            rules: Rules::new(options, rate),
            options,
            clock: SongClock::new(),
            holding: Holding::new(rate),
            out: Outbox::new(),
            scratch: Scratch::new(),
            one: Tape::new(LoopId::One, fade, long, settle, late_foot),
            two: Tape::new(LoopId::Two, fade, long, settle, late_foot),
            takes: [None; 2],
            specs: [auto_bars; 2],
            presses: [None; PRESSES],
            resume: [None; 2],
            song: [None; 4],
            song_done: [None; 4],
            from: None,
            from_song: false,
            seen: false,
            now: 0,
            skew: 0,
            shifts: Shifts::default(),
            shift: 0,
            cut: false,
            limited: false,
            arrival: 0,
            origin: 0.0,
            full: [false; 2],
            told: [None; 2],
        }
    }

    /// Takes a press, to be carried out in the block that holds its run
    /// frame, or in the next one if that is past. With 32 waiting it is
    /// lost. // RT
    pub fn press(&mut self, p: TimedPress) {
        if let Some(place) = self.presses.iter_mut().find(|place| place.is_none()) {
            *place = Some(p);
        }
    }

    /// In the next block the loop plays on, as if its round had begun `ago`
    /// frames before that. For one that is stopped and has layers: it does
    /// nothing else, whatever the loop is by then, and never records. // RT
    pub fn resume(&mut self, id: LoopId, ago: u64) {
        *of(&mut self.resume, id) = Some(ago);
    }

    /// Has the song's next Play start the loops as if it had begun at the
    /// place `from`, wherever it does begin: what counts of it is the run
    /// frame, the position, the tempo and the meter. A Play after that place
    /// comes in where the loops would be by now; for one before it they are
    /// silent until then. // RT
    pub fn start_from(&mut self, from: &BlockFacts) {
        // As in the first block, should it not have come yet.
        let run = self.own_run(from.run) + arrival(from);
        self.from = Some((run, Section::from_facts(from, run)));
        self.from_song = false;
    }

    /// Whether, since the last call, a recording or an overdub started for a
    /// sound that comes in later than the engine can place. // RT
    pub fn take_limited(&mut self) -> bool {
        std::mem::take(&mut self.limited)
    }

    /// Takes out the earliest of the presses that wait for their time. // RT
    pub fn take_press(&mut self) -> Option<Press> {
        self.next_press(FAR).map(|(press, _, _)| press)
    }

    /// Whether a block at `run` comes so long after the last one that
    /// recording is over. // RT
    pub fn ends_takes(&self, run: u64) -> bool {
        let own = self.own_run(run);
        self.seen && run <= FAR.unsigned_abs() && own <= FAR && own - self.now > self.long_gap
    }

    /// Takes new settings; they act from the next press. // RT
    pub fn set_options(&mut self, o: Options) {
        self.options = o;
        self.rules.set_options(o);
    }

    /// The length setting for the loop's next recording. // RT
    pub fn set_length(&mut self, id: LoopId, spec: LengthSpec) {
        *of(&mut self.specs, id) = spec;
    }

    /// Sets the loop's switches, its level (a factor), and how many of its
    /// layers sound, from the front. They act at once, with a fade. After a
    /// new layer, `shown` must count it, or it is undone: give what
    /// [`LoopEngine::view`] says, unless it is to change. // RT
    pub fn set(&mut self, id: LoopId, reverse: bool, half: bool, level: f32, shown: u16) {
        let now = self.now;
        if (reverse, half) != (self.tape(id).reverse, self.tape(id).half) {
            self.hold_back(id);
        }
        let (tape, mut w) = self.parts(id);
        let fade = if tape.sounds() { tape.fade } else { 0 };
        tape.level.go_to(level, fade);
        if usize::from(shown) != tape.shown {
            tape.show(usize::from(shown), &mut w);
        }
        if (reverse, half) == (tape.reverse, tape.half) {
            return;
        }
        tape.half = half;
        if tape.voice.is_some() {
            let rounds = if tape.rounds.half == half {
                tape.rounds
            } else {
                tape.rounds.with_half(half, now)
            };
            tape.turn(rounds, reverse, &mut w);
        } else {
            tape.reverse = reverse;
            tape.rounds.half = half;
        }
    }

    /// Starts to fade the loop out over 5 ms, wherever it goes; it keeps its
    /// time. False: it sounds nothing now, so there is nothing to wait for.
    /// Its gate is shut then too, so that one which starts meanwhile is not
    /// heard: [`LoopEngine::open_gates`] must follow in either case. // RT
    pub fn close_gate(&mut self, id: LoopId) -> bool {
        let (tape, _) = self.parts(id);
        tape.opens = false;
        if !tape.sounds() || tape.gate.is_shut() {
            tape.gate.go_to(0.0, 0);
            return false;
        }
        tape.gate.go_to(0.0, tape.fade);
        true
    }

    /// Fades in again what [`LoopEngine::close_gate`] faded out, from the
    /// next block's first frame on, however late that comes. // RT
    pub fn open_gates(&mut self) {
        self.one.opens = true;
        self.two.opens = true;
    }

    /// Puts a loop from the song in the place of this one, which comes
    /// back. All its layers sound until [`LoopEngine::set`] says otherwise.
    /// If the loop is playing, the new one plays on in its place. A
    /// recording in progress is dropped. Layers of the old loop that the
    /// host has not been told of come through [`Port::send`] instead.
    ///
    /// A loop that cannot be played comes straight back in `Err`: one with
    /// more than [`super::MAX_LAYERS`] places, or without a usable
    /// length. // RT
    pub fn load(&mut self, id: LoopId, loop_: LoadedLoop) -> Result<LoadedLoop, LoadedLoop> {
        let on = loop_.on;
        let was_on = self.rules.is_on(id);
        self.hold_back(id);
        let (tape, mut w) = self.parts(id);
        let old = tape.load(loop_, &mut w)?;
        let full = tape.count > 0;
        self.rules.loaded(id, full, on);
        *of(&mut self.takes, id) = None;
        Ok(LoadedLoop { on: was_on, ..old })
    }

    /// Whether the loop has a finished layer that the host has not been
    /// told of with [`Out::LayerDone`], one whose last input is still to come
    /// in included. Until it has, neither the loop nor how many of its layers
    /// sound should be changed by the song: the host does not know yet what
    /// the loop is. // RT
    pub fn unannounced(&self, id: LoopId) -> bool {
        let ended = self.takes.get(index(id)).copied().flatten().is_none();
        self.tape(id).unannounced(ended) || self.out.unannounced(id)
    }

    /// The loop as its card shows it. // RT
    pub fn view(&self, id: LoopId) -> LoopView {
        let tape = self.tape(id);
        let made = &tape.made;
        let take = self.takes.get(index(id)).copied().flatten();
        let state = self.rules.state(id);
        let mut view = LoopView {
            state,
            on: self.rules.is_on(id),
            position: 0.0,
            layers: tape.count as u16,
            shown: tape.shown as u16,
            len_beats: if tape.rounds.half {
                made.half_beats
            } else {
                made.beats()
            },
            frames: tape.rounds.sounding().round() as u64,
            bpm: made.bpm,
            offset_beats: made.offset_beats,
        };
        let mut part = 0.0;
        if let Some(voice) = tape.voice.filter(|v| v.from <= self.now) {
            let round = tape.rounds.round_at(self.now.max(voice.from));
            part = (self.now - round.start) as f64 / round.len as f64;
        } else if let Some(take) = take {
            let so_far = (self.now - take.start).max(0);
            view.frames = so_far.unsigned_abs();
            view.bpm = take.grid.bpm;
            view.offset_beats = take.offset_beats;
            if let Some(end) = take.end.or(take.set_end) {
                part = so_far as f64 / (end - take.start).max(1) as f64;
            }
        }
        if !view.bpm.is_finite() {
            view.bpm = 0.0;
        }
        view.position = part.clamp(0.0, 1.0) as f32;
        view
    }

    /// Adds the loops to a block of audio, and records from it. The dry
    /// sound stays as it is, but for samples that are not finite, which
    /// become silence. // RT
    pub fn process(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        facts: &BlockFacts,
        port: &mut dyn Port,
    ) {
        self.process_split(l, r, facts, port, [None, None]);
    }

    /// As [`LoopEngine::process`], but a loop that has a buffer in `outs`
    /// goes there, and not into `l` and `r`. All of the buffer is
    /// written. // RT
    pub fn process_split(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        facts: &BlockFacts,
        port: &mut dyn Port,
        mut outs: [Option<LoopOut<'_>>; 2],
    ) {
        for out in outs.iter_mut().flatten() {
            out.left.fill(0.0);
            out.right.fill(0.0);
        }
        for s in l.iter_mut().chain(r.iter_mut()) {
            if !s.is_finite() {
                *s = 0.0;
            }
        }
        self.begin_block(facts, port);
        let n = l.len().min(r.len());
        let mut done = 0;
        while done < n {
            self.events(port);
            let most = (n - done).min(PIECE);
            let piece = self
                .next_event()
                .and_then(|at| usize::try_from(at - self.now).ok())
                .map_or(most, |p| p.clamp(1, most));
            let l = l.get_mut(done..done + piece).unwrap_or_default();
            let r = r.get_mut(done..done + piece).unwrap_or_default();
            Holding::push(&mut self.holding, self.now.unsigned_abs(), l, r);
            let until = self.now + piece as i64;
            for id in BOTH {
                self.record(id, until, port);
            }
            let tapes = [&mut self.one, &mut self.two];
            for (tape, out) in tapes.into_iter().zip(&mut outs) {
                let (l, r) = match out {
                    Some(out) => (
                        out.left.get_mut(done..done + piece).unwrap_or_default(),
                        out.right.get_mut(done..done + piece).unwrap_or_default(),
                    ),
                    None => (&mut *l, &mut *r),
                };
                tape.render(self.now, l, r, &mut self.scratch);
            }
            self.now = until;
            done += piece;
        }
        self.send(port);
    }

    /// The loop. // RT
    fn tape(&self, id: LoopId) -> &Tape {
        match id {
            LoopId::One => &self.one,
            LoopId::Two => &self.two,
        }
    }

    /// A loop that is about to follow its recording has begun to come in, but
    /// what it follows changes: it waits again. // RT
    fn hold_back(&mut self, id: LoopId) {
        let waits = self.takes.get(index(id)).copied().flatten().is_some();
        let (tape, mut w) = self.parts(id);
        if waits && tape.voice.is_some() {
            tape.stop(&mut w);
        }
    }

    /// The loop, and what it works with. // RT
    fn parts(&mut self, id: LoopId) -> (&mut Tape, Work<'_>) {
        let tape = match id {
            LoopId::One => &mut self.one,
            LoopId::Two => &mut self.two,
        };
        let work = Work {
            holding: &self.holding,
            out: &mut self.out,
            scratch: &mut self.scratch,
            now: self.now,
        };
        (tape, work)
    }

    /// The host's run frame `run` on the engine's own count, which never
    /// goes back. // RT
    fn own_run(&self, run: u64) -> i64 {
        i64::try_from(run).map_or(FAR, |run| run.min(FAR)) + self.skew
    }

    /// Takes in what the host says about the block. // RT
    fn begin_block(&mut self, facts: &BlockFacts, port: &mut dyn Port) {
        let mut run = self.own_run(facts.run);
        if facts.run > FAR.unsigned_abs() || run > FAR {
            // Too far to be true, or to be counted.
            run = self.now;
        }
        let seen = std::mem::replace(&mut self.seen, true);
        if !seen {
            self.now = run;
        } else if run < self.now {
            // The device counts from the start again. The loops go on.
            self.skew += self.now - run;
        } else if run > self.now {
            let gap = run - self.now;
            if self.ends_takes(facts.run) {
                self.late_presses(port);
                self.break_off(port);
            }
            for tape in [&mut self.one, &mut self.two] {
                tape.tail.skip(gap);
                if tape.gate.is_closing() {
                    // Nothing was heard of it: there is no more to fade out.
                    tape.gate.land();
                } else {
                    tape.gate.skip(gap);
                }
            }
            self.now = run;
            // What plays next may be what the gap left unwritten.
            for id in BOTH {
                self.record(id, run, port);
            }
        }
        for tape in [&mut self.one, &mut self.two] {
            if std::mem::take(&mut tape.opens) {
                let fade = if tape.sounds() { tape.fade } else { 0 };
                tape.gate.go_to(1.0, fade);
            }
        }
        self.shifts = facts.shift;
        let was = std::mem::replace(&mut self.arrival, arrival(facts));
        self.clock.follow(facts, self.now, self.arrival);
        if seen && facts.playing && !facts.song_started && was != self.arrival {
            self.put_off(self.arrival - was);
        }
        let song = match (facts.song_stopped, facts.song_started) {
            (true, true) if !facts.playing => [Some(Press::SongPlay), Some(Press::SongStop)],
            (stopped, started) => [
                stopped.then_some(Press::SongStop),
                started.then_some(Press::SongPlay),
            ],
        };
        for press in song.into_iter().flatten() {
            self.song_did(press, facts);
        }
        let plays = |s: &Option<(Press, i64)>| s.is_some_and(|(p, _)| p == Press::SongPlay);
        if facts.jumped && self.from_song && self.song.iter().any(plays) {
            // It jumped before the loops began: they begin there.
            self.starts_here(facts);
        }
        let mut first = true;
        for id in BOTH {
            let ago = of(&mut self.resume, id).take();
            if let Some(ago) = ago.filter(|_| self.rules.resumed(id)) {
                let ago = i64::try_from(ago).map_or(FAR, |ago| ago.min(FAR));
                let start = self.now.saturating_sub(ago);
                self.go_on(id, start, std::mem::take(&mut first));
            }
        }
        if facts.jumped && facts.playing && !facts.song_started {
            self.find_the_beat(self.now);
            self.note_song(Done::Jump);
        }
    }

    /// The song's own `press` comes by here as late as its sound. // RT
    fn song_did(&mut self, press: Press, facts: &BlockFacts) {
        let mut at = self.now + self.arrival;
        if press == Press::SongPlay {
            if std::mem::take(&mut self.from_song) {
                self.from = None;
            }
            if let Some((from, _)) = self.from {
                at = at.max(from);
            } else if self.arrival > 0 {
                self.starts_here(facts);
            }
        } else {
            // One that is still to come does not come any more.
            for s in &mut self.song {
                *s = s.filter(|(press, when)| *press != Press::SongPlay || *when <= at);
            }
        }
        // The empty places to the end. Should none be left, the oldest goes.
        self.song.sort_by_key(Option::is_none);
        if self.song.iter().all(Option::is_some) {
            self.song.rotate_left(1);
            self.song[3] = None;
        }
        if let Some(place) = self.song.iter_mut().find(|s| s.is_none()) {
            *place = Some((press, at));
        }
    }

    /// The loops start as the song does at the place in `facts`. // RT
    fn starts_here(&mut self, facts: &BlockFacts) {
        let at = self.now + self.arrival;
        self.from = Some((at, Section::from_facts(facts, at)));
        self.from_song = true;
    }

    /// The song's own press that comes by at or before the next frame. // RT
    fn next_song_press(&mut self) -> Option<Press> {
        let next = self.song.iter_mut().find(|s| s.is_some())?;
        let (press, _) = next.take_if(|(_, at)| *at <= self.now)?;
        Some(press)
    }

    /// The song comes by `by` frames later from now on, and so do the loops
    /// that go with it. // RT
    fn put_off(&mut self, by: i64) {
        self.origin += by as f64;
        for (_, at) in self.song.iter_mut().flatten() {
            *at += by;
        }
        if let Some((at, from)) = &mut self.from {
            *at += by;
            from.put_off(by);
        }
        for id in BOTH {
            let Some(mut take) = *of(&mut self.takes, id) else {
                let (tape, mut w) = self.parts(id);
                if let Some(voice) = tape.voice {
                    let by = by + tape.later.map_or(0, |(_, by)| by);
                    move_rounds(tape, by, &mut w);
                    if voice.from > w.now {
                        tape.start((voice.from + by).max(w.now), &mut w);
                    }
                }
                continue;
            };
            if take.start > self.now {
                self.parts(id).0.move_first(by);
                take.start += by;
                take.set_end = take.set_end.map(|end| end + by);
            } else {
                take.late += by;
                self.hold_back(id);
            }
            *of(&mut self.takes, id) = Some(take);
        }
    }

    /// A long gap comes: ends every recording here, as if pressed. // RT
    fn break_off(&mut self, port: &mut dyn Port) {
        for id in BOTH {
            let now = self.now;
            let acts = self.rules.ended(id, now.unsigned_abs());
            self.carry_out(acts, now, port);
            if self.takes.get(index(id)).copied().flatten().is_some() {
                self.parts(id).0.cut_first(now);
            }
        }
    }

    /// Keeps what the song did just now. // RT
    fn note_song(&mut self, done: Done) {
        self.song_done.rotate_left(1);
        let [.., last] = &mut self.song_done;
        *last = Some((done, self.now));
    }

    /// The song jumped at run frame `at`: moves what counts by its
    /// beats onto the beat, by less than a beat. // RT
    fn find_the_beat(&mut self, at: i64) {
        let here = self.clock.now();
        self.origin += here.off_the_beat(self.origin, here.beat(), self.now);
        for id in BOTH {
            let take = *of(&mut self.takes, id);
            if let Some(mut take) = take {
                if take.start > at {
                    let by = here.off_the_beat(take.start as f64, take.beat, self.now);
                    let by = by.round() as i64;
                    self.parts(id).0.move_first(by);
                    take.start += by;
                    take.set_end = take.set_end.map(|end| end + by);
                } else {
                    take.jumped = true;
                    self.hold_back(id);
                }
                *of(&mut self.takes, id) = Some(take);
            } else {
                self.onto_the_beat(id);
            }
        }
    }

    /// Moves a playing loop onto the song's beat, unless it is free or has
    /// another tempo. // RT
    fn onto_the_beat(&mut self, id: LoopId) {
        let here = self.clock.now();
        let small = self.small_shift;
        let (tape, mut w) = self.parts(id);
        let Some(voice) = tape.voice else {
            return;
        };
        let by = beat_offset(tape, &here, w.now);
        tape.later = None;
        // Rounding puts a loop up to a frame beside the beat.
        if by.abs() <= 1.0 {
            return;
        }
        let by = by.round() as i64;
        if by.abs() < small && voice.from <= w.now {
            tape.later = Some((tape.rounds.next_start(w.now + 1), by));
            return;
        }
        move_rounds(tape, by, &mut w);
        if voice.from > w.now {
            // It waits for its beat, which has moved.
            tape.start((voice.from + by).max(w.now), &mut w);
        }
    }

    /// Carries out the presses made before the next frame. // RT
    fn late_presses(&mut self, port: &mut dyn Port) {
        while let Some((press, run, source)) = self.next_press(self.now - 1) {
            self.records_from(source);
            self.arrive_all(run, port);
            let places = BOTH.map(|id| self.stopped_place(id));
            self.carry_out_press(press, run, port);
            self.song_again(run, places, port);
        }
        self.arrive_all(self.now, port);
    }

    /// Does all that is due at the next frame. // RT
    fn events(&mut self, port: &mut dyn Port) {
        // Those that come late were pressed before the song's own.
        self.late_presses(port);
        while let Some(press) = self.next_song_press() {
            self.carry_out_press(press, self.now, port);
            self.note_song(Done::Press(press));
        }
        while let Some((press, run, source)) = self.next_press(self.now) {
            self.records_from(source);
            self.carry_out_press(press, run, port);
            // One that comes in later must not undo this.
            self.song_done = [None; 4];
            self.arrive_all(self.now, port);
        }
        self.arrive_all(self.now, port);
    }

    /// The next press records what comes from `source`. // RT
    fn records_from(&mut self, source: LoopSource) {
        let shift = self.shifts.of(source);
        self.shift = shift.clamp(0, self.most_shift);
        self.cut = shift > self.most_shift;
    }

    /// A press made at run frame `run` came in late: the song's Stop, Play
    /// or jump that came after it now meets what it did. A loop that was
    /// stopped, which this started and the song's Stop stops at once, keeps
    /// its distance in `places`. // RT
    fn song_again(&mut self, run: i64, places: [Option<f64>; 2], port: &mut dyn Port) {
        for i in 0..self.song_done.len() {
            let done = self.song_done.get(i).copied().flatten();
            let Some((done, at)) = done.filter(|(_, at)| *at > run) else {
                // A later press has met what it did: it is over.
                if let Some(done) = self.song_done.get_mut(i) {
                    *done = None;
                }
                continue;
            };
            self.arrive_all(at, port);
            match done {
                Done::Press(song) => {
                    self.carry_out_press(song, at, port);
                    if song == Press::SongStop {
                        self.put_back(places);
                    }
                }
                Done::Jump => self.find_the_beat(at),
            }
        }
    }

    /// The distance of a loop that is stopped. // RT
    fn stopped_place(&self, id: LoopId) -> Option<f64> {
        let stopped = self.rules.state(id) == LoopState::Stopped;
        stopped.then_some(self.tape(id).made.offset_beats)
    }

    /// Gives the loops that are stopped again their distances. // RT
    fn put_back(&mut self, places: [Option<f64>; 2]) {
        for (id, place) in BOTH.into_iter().zip(places) {
            if let Some(place) = place.filter(|_| self.stopped_place(id).is_some()) {
                self.parts(id).0.made.offset_beats = place;
            }
        }
    }

    /// Takes the earliest press at or before run frame `until`. // RT
    fn next_press(&mut self, until: i64) -> Option<(Press, i64, LoopSource)> {
        let mut first: Option<(usize, i64)> = None;
        for (i, press) in self.presses.iter().enumerate() {
            let Some(press) = press else {
                continue;
            };
            let run = self.press_run(press);
            if run <= until && first.is_none_or(|(_, at)| run < at) {
                first = Some((i, run));
            }
        }
        let (i, run) = first?;
        let press = self.presses.get_mut(i)?.take()?;
        Some((press.press, run, press.source))
    }

    /// The run frame of a press; one that lies too far ahead to be true is
    /// taken as made now. // RT
    fn press_run(&self, press: &TimedPress) -> i64 {
        let run = self.own_run(press.run);
        if run > self.now + 2 * self.long_gap {
            self.now
        } else {
            run.max(0)
        }
    }

    /// The next run frame at which something happens by itself or by a
    /// press that is waiting. // RT
    fn next_event(&self) -> Option<i64> {
        let presses = self.presses.iter().flatten();
        let presses = presses.map(|p| self.press_run(p));
        let takes = self.takes.iter().flatten();
        let takes = takes.flat_map(|t| {
            let end = t.end.or(t.set_end);
            [Some(t.start), end, end.map(|end| end - self.fade)]
        });
        let loops = [&self.one, &self.two].into_iter().flat_map(|tape| {
            let ending = tape.voice.and_then(|v| match v.ending {
                Ending::Never => None,
                Ending::At(at) => Some(at),
                Ending::Fade(_, to) => Some(to),
            });
            [ending, tape.later.map(|(at, _)| at)]
        });
        let all = takes.chain(loops).flatten().chain(presses);
        let song = self.song.iter().flatten().map(|(_, at)| *at);
        all.chain(song).filter(|at| *at > self.now).min()
    }

    /// [`LoopEngine::arrive`] for both loops. // RT
    fn arrive_all(&mut self, at: i64, port: &mut dyn Port) {
        for id in BOTH {
            self.arrive(id, at, port);
        }
    }

    /// Does what the loop was waiting for, if its time was at or before run
    /// frame `at`. // RT
    fn arrive(&mut self, id: LoopId, at: i64, port: &mut dyn Port) {
        if let Some(take) = *of(&mut self.takes, id) {
            if take.start <= at {
                self.rules.arrived(id, LoopState::Recording);
            }
            // A little ahead, so that the loop can come in before its start.
            let by_itself = take.set_end.filter(|end| *end - self.fade <= at);
            if let Some(end) = by_itself.filter(|_| self.rules.state(id) == LoopState::Recording) {
                let acts = self.rules.ended(id, end.unsigned_abs());
                self.carry_out(acts, end, port);
            }
        }
        // Read again: it may have ended just now.
        if let Some((take, end)) = of(&mut self.takes, id).and_then(|t| Some((t, t.end?))) {
            let (tape, mut w) = self.parts(id);
            let moves = take.jumped || take.late != 0;
            let waits = take.then_play && !moves && tape.voice.is_none();
            if waits && end > w.now && end - tape.fade <= w.now {
                tape.start(end, &mut w);
            }
            if end <= at {
                *of(&mut self.takes, id) = None;
                self.parts(id).0.first_end = end;
                if take.then_play {
                    let here = self.clock.now();
                    let (tape, mut w) = self.parts(id);
                    if take.late != 0 {
                        move_rounds(tape, take.late, &mut w);
                    }
                    if take.jumped {
                        let by = beat_offset(tape, &here, w.now).round() as i64;
                        if by != 0 {
                            move_rounds(tape, by, &mut w);
                        }
                    }
                    if tape.voice.is_none() {
                        tape.start(end.max(w.now), &mut w);
                    }
                    tape.began = end;
                    self.rules.arrived(id, LoopState::Playing);
                } else {
                    self.rules.arrived(id, LoopState::Stopped);
                }
            }
        }
        let (tape, mut w) = self.parts(id);
        if let Some((_, by)) = tape.later.filter(|(when, _)| *when <= at) {
            move_rounds(tape, by, &mut w);
        }
        let over = tape.voice.is_none_or(|v| match v.ending {
            Ending::Never => false,
            Ending::At(when) | Ending::Fade(_, when) => when <= at,
        });
        if over && self.rules.state(id) == LoopState::Ending {
            let (tape, mut w) = self.parts(id);
            tape.stop(&mut w);
            self.rules.arrived(id, LoopState::Stopped);
        }
    }

    /// What `press`, made at run frame `run`, does. // RT
    fn carry_out_press(&mut self, press: Press, run: i64, port: &mut dyn Port) {
        for id in BOTH {
            // One from before what the loop has done meanwhile meets it as
            // it was then.
            let take = *of(&mut self.takes, id);
            if take.is_some_and(|take| run < take.start) {
                self.rules.waits_again(id);
            }
            let end = match self.rules.state(id) {
                LoopState::Playing | LoopState::Stopped => Some(self.tape(id).first_end),
                LoopState::Finishing => take.and_then(|take| take.end),
                _ => None,
            };
            // Either loop's button ends a recording, and so does a stop.
            let ends = matches!(press, Press::Loop(_) | Press::Stop | Press::SongStop);
            if ends && end.is_some_and(|end| run < end) {
                self.rules.pressed_before_end(id, press, run.unsigned_abs());
                if press == Press::Loop(id) {
                    return;
                }
            }
        }
        let play = press == Press::SongPlay && self.options.with_song;
        if play {
            let (run, here) = self.from.unwrap_or((run, self.clock.now()));
            let bar = here.bar_before(here.beats_at(run as f64));
            self.origin = here.run_at(bar);
        }
        let acts = self.rules.press(press, run.unsigned_abs());
        self.carry_out(acts, run, port);
        if play {
            self.from = None;
            self.keep_distances();
        }
    }

    /// The origin has moved: gives the loops that did not start with it
    /// their new distance. // RT
    fn keep_distances(&mut self) {
        let here = self.clock.now();
        let origin = self.origin;
        for id in BOTH {
            let distance = |start: i64, beat: f64| {
                let off = here.quarters(start as f64 - origin);
                on_a_beat(off, beat > 0.0, &here.grid)
            };
            let taken = of(&mut self.takes, id).as_mut().map(|take| {
                take.jumped = true;
                take.offset_beats = distance(take.start, take.beat);
                take.offset_beats
            });
            if taken.is_some() {
                self.hold_back(id);
            }
            let ending = self.rules.state(id) == LoopState::Ending;
            let (tape, _) = self.parts(id);
            if let Some(offset) = taken {
                tape.made.offset_beats = offset;
            } else if ending {
                tape.made.offset_beats = distance(tape.rounds.start, tape.made.beat);
            }
        }
    }

    /// Records the input before run frame `until`. // RT
    fn record(&mut self, id: LoopId, until: i64, port: &mut dyn Port) {
        // Nothing past an end that is set, though it is not reached yet.
        let take = of(&mut self.takes, id).filter(|take| take.end.is_none());
        let end = take.and_then(|take| take.set_end);
        let shift = self.tape(id).capture.newest_shift();
        let until = end.map_or(until, |end| until.min(end + shift));
        // Each time the memory runs out, less is left to record.
        for _ in 0..4 {
            let (tape, mut w) = self.parts(id);
            match tape.record(until, &mut w, port) {
                Progress::UpToDate => return,
                Progress::Full { close } => self.run_out(id, close, port),
            }
        }
    }

    /// Hands the host what is ready for it. // RT
    fn send(&mut self, port: &mut dyn Port) {
        let (one, two) = (&mut self.one, &mut self.two);
        let sent = self.out.send(port, |finished, port| {
            let tape = match finished.id {
                LoopId::One => &mut *one,
                LoopId::Two => &mut *two,
            };
            tape.send_before(finished.layer, port)
        });
        let all = sent && self.one.send(self.now, port) && self.two.send(self.now, port);
        if !all {
            return;
        }
        for id in BOTH {
            if *of(&mut self.full, id) {
                if port.send(Out::Full(id)).is_err() {
                    return;
                }
                *of(&mut self.full, id) = false;
            }
        }
        let views = BOTH.map(|id| {
            let mut view = self.view(id);
            view.position = 0.0;
            if self.takes.get(index(id)).copied().flatten().is_some() {
                view.frames = 0;
            }
            Some(view)
        });
        if self.told == [None; 2] {
            // The first block: the host knows of nothing yet.
            self.told = views;
        }
        if self.told != views && port.send(Out::Changed).is_ok() {
            self.told = views;
        }
    }
}

/// How many frames later the song comes by. // RT
fn arrival(facts: &BlockFacts) -> i64 {
    i64::try_from(facts.arrival).map_or(FAR, |a| a.min(FAR))
}

/// A distance in quarter notes, put on a beat if it should be on one: a
/// change of tempo may have taken it off. // RT
fn on_a_beat(distance: f64, synced: bool, grid: &Grid) -> f64 {
    let beat = grid.quarters_per_beat;
    if synced && beat.is_finite() && beat > 0.0 {
        (distance / beat).round() * beat
    } else {
        distance
    }
}

/// How far to move a loop onto the song's beat: 0 if it is free or has
/// another tempo. // RT
fn beat_offset(tape: &Tape, here: &Section, now: i64) -> f64 {
    let made = &tape.made;
    if made.beat <= 0.0 || (made.bpm - here.grid.bpm).abs() > 1e-6 * made.bpm {
        return 0.0;
    }
    here.off_the_beat(tape.rounds.start as f64, made.beat, now)
}

/// Moves a loop's rounds by some frames from now on. // RT
fn move_rounds(tape: &mut Tape, by: i64, w: &mut Work) {
    let rounds = Rounds {
        start: tape.rounds.start + by,
        ..tape.rounds
    };
    tape.turn(rounds, tape.reverse, w);
}
