//! The button rules (looper design, "How it behaves"): what each press
//! means for two loops and one Stop. A state machine only: it answers a
//! press with [`Act`]s, which the engine carries out on the audio.
//!
//! All of [`Rules`] runs on the audio thread. A function marked `// RT`
//! never allocates, frees, locks or panics.

/// How long after a press the same button is taken to be bouncing.
const BOUNCE_SECONDS: f64 = 0.040;
/// How near a loop's automatic end a press of its button means that same
/// end.
const ENDED_SECONDS: f64 = 0.150;

/// One of the two loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopId {
    /// Loop 1.
    One,
    /// Loop 2.
    Two,
}

impl LoopId {
    /// The other loop. // RT
    pub(super) fn other(self) -> LoopId {
        match self {
            LoopId::One => LoopId::Two,
            LoopId::Two => LoopId::One,
        }
    }
}

/// What a loop is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopState {
    /// Nothing recorded.
    Empty,
    /// Pressed to record, waiting for its beat.
    Waiting,
    /// Recording its first layer.
    Recording,
    /// The end was pressed early: recording on to the rounded end.
    Finishing,
    /// Playing, or waiting for its beat to play.
    Playing,
    /// Playing and recording another layer.
    Overdubbing,
    /// Stopped by a press, still sounding to the loop's end or fading.
    Ending,
    /// Recorded and silent.
    Stopped,
}

/// When Stop silences a playing loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopAt {
    /// At once.
    Now,
    /// At the end of the loop.
    LoopEnd,
    /// Fading over the rest of the loop.
    Fade,
}

/// The settings that change what a press means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Take Turns: one loop plays at a time.
    pub take_turns: bool,
    /// When a stopped loop falls silent.
    pub stop_at: StopAt,
    /// With Song: the song's Play and Stop reach the loops.
    pub with_song: bool,
}

/// One press, of a button or of the song's transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// A loop's button.
    Loop(LoopId),
    /// The looper's Stop.
    Stop,
    /// One loop stops at once, for its track (To Track). It is no button.
    StopLoop(LoopId),
    /// Clear on one loop.
    Clear(LoopId),
    /// Clear both loops.
    ClearAll,
    /// The song started.
    SongPlay,
    /// The song stopped.
    SongStop,
}

/// One thing for the engine to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Record the loop's first layer.
    StartRecording(LoopId),
    /// End the first layer, at once or at its rounded end.
    EndRecording {
        /// The loop.
        id: LoopId,
        /// Whether it then plays.
        then_play: bool,
    },
    /// Play a stopped loop from its top.
    PlayFromTop(LoopId),
    /// Start recording another layer.
    OpenOverdub(LoopId),
    /// Keep what the overdub has recorded and stop recording.
    KeepOverdub(LoopId),
    /// Drop the overdub's current round and stop recording.
    DropRound(LoopId),
    /// Stop the loop's sound.
    Silence(LoopId, StopAt),
    /// Take back an ending: play on.
    PlayOn(LoopId),
    /// Remove everything recorded.
    Erase(LoopId),
    /// Play a loop in its place against the song.
    StartWithSong(LoopId),
}

/// The most acts one press can give.
const MAX_ACTS: usize = 8;

/// The acts one press gives, in the order to carry them out. Held in
/// place: iterate it.
#[derive(Debug, Clone, Copy)]
pub struct Acts {
    /// Filled from the front.
    list: [Option<Act>; MAX_ACTS],
}

impl Acts {
    /// Puts `act` after the others. No press gives more than
    /// [`MAX_ACTS`]. // RT
    fn add(&mut self, act: Act) {
        if let Some(place) = self.list.iter_mut().find(|a| a.is_none()) {
            *place = Some(act);
        }
    }
}

impl IntoIterator for Acts {
    type Item = Act;
    type IntoIter = std::iter::Flatten<std::array::IntoIter<Option<Act>, MAX_ACTS>>;

    /// The acts in order. // RT
    fn into_iter(self) -> Self::IntoIter {
        self.list.into_iter().flatten()
    }
}

/// What the rules hold for one loop.
#[derive(Debug, Clone, Copy)]
struct Side {
    state: LoopState,
    /// From when it plays until the looper stops it.
    on: bool,
    /// What the last [`Act::EndRecording`] said.
    then_play: bool,
    /// The run frame of the last accepted press of the loop's button.
    pressed: Option<u64>,
    /// The same for its Clear.
    cleared: Option<u64>,
    /// The run frame at which its recording last ended by itself.
    ended: Option<u64>,
}

const EMPTY: Side = Side {
    state: LoopState::Empty,
    on: false,
    then_play: false,
    pressed: None,
    cleared: None,
    ended: None,
};

/// The button rules for the two loops.
#[derive(Debug, Clone)]
pub struct Rules {
    one: Side,
    two: Side,
    options: Options,
    /// The loop last started or resumed by its button.
    last_started: LoopId,
    /// The run frame of the last accepted Stop.
    stopped: Option<u64>,
    /// The same for Clear all.
    cleared_all: Option<u64>,
    /// [`BOUNCE_SECONDS`] in frames.
    bounce: u64,
    /// [`ENDED_SECONDS`] in frames.
    ended: u64,
}

impl Rules {
    /// Two empty loops.
    pub fn new(options: Options, sample_rate: f64) -> Rules {
        Rules {
            one: EMPTY,
            two: EMPTY,
            options,
            last_started: LoopId::One,
            stopped: None,
            cleared_all: None,
            // A cast from f64 saturates, and gives 0 for NaN.
            bounce: (sample_rate * BOUNCE_SECONDS).round() as u64,
            ended: (sample_rate * ENDED_SECONDS).round() as u64,
        }
    }

    /// Takes new settings. They act from the next press. // RT
    pub fn set_options(&mut self, o: Options) {
        self.options = o;
    }

    /// What `p`, pressed at run frame `run`, does. A button pressed again
    /// within 40 ms does nothing, nor does a loop's button within 150 ms of
    /// that loop ending by itself; what is no button is always taken. // RT
    pub fn press(&mut self, p: Press, run: u64) -> Acts {
        let mut acts = Acts {
            list: [None; MAX_ACTS],
        };
        if self.bounced(p, run) || self.meant_the_end(p, run) {
            return acts;
        }
        match p {
            Press::Loop(id) => self.loop_button(id, &mut acts),
            Press::Stop => {
                self.stop_button(LoopId::One, &mut acts);
                self.stop_button(LoopId::Two, &mut acts);
            }
            Press::StopLoop(id) => self.stop_loop(id, &mut acts),
            Press::Clear(id) => self.clear_button(id, &mut acts),
            Press::ClearAll => {
                self.clear_button(LoopId::One, &mut acts);
                self.clear_button(LoopId::Two, &mut acts);
            }
            Press::SongPlay if self.options.with_song => self.song_play(&mut acts),
            Press::SongStop if self.options.with_song => {
                self.song_stop(LoopId::One, &mut acts);
                self.song_stop(LoopId::Two, &mut acts);
            }
            Press::SongPlay | Press::SongStop => {}
        }
        acts
    }

    /// A recording reached its set length, or ran out of memory, at run
    /// frame `run`: it ends as if its button had been pressed. A loop still
    /// waiting to record is given up. // RT
    pub fn ended(&mut self, id: LoopId, run: u64) -> Acts {
        let mut acts = Acts {
            list: [None; MAX_ACTS],
        };
        match self.state(id) {
            LoopState::Waiting => self.erase(id, &mut acts),
            LoopState::Recording => {
                self.end_recording(id, true, &mut acts);
                let side = self.side(id);
                side.on = true;
                side.ended = Some(run);
            }
            LoopState::Overdubbing => {
                acts.add(Act::KeepOverdub(id));
                let side = self.side(id);
                side.state = LoopState::Playing;
                side.ended = Some(run);
            }
            _ => {}
        }
        acts
    }

    /// The loop was replaced by one from the song: `full` if it holds
    /// anything, `on` as the song has it. A loop that is playing stays
    /// playing; its overdub is over. // RT
    pub fn loaded(&mut self, id: LoopId, full: bool, on: bool) {
        use LoopState::{Empty, Ending, Overdubbing, Playing, Stopped};
        let side = self.side(id);
        side.ended = None;
        side.state = match side.state {
            _ if !full => Empty,
            Playing | Overdubbing => Playing,
            Ending => Ending,
            _ => Stopped,
        };
        match side.state {
            Empty => side.on = false,
            Stopped => side.on = on,
            _ => {}
        }
    }

    /// A stopped loop is to play on as it did before the audio restarted.
    /// False, and nothing changes, if it is not stopped. // RT
    pub fn resumed(&mut self, id: LoopId) -> bool {
        let side = self.side(id);
        if side.state != LoopState::Stopped {
            return false;
        }
        side.state = LoopState::Playing;
        side.on = true;
        self.last_started = id;
        true
    }

    /// A press came in from before the loop's beat, though it records by
    /// now: it waits again, for that press. // RT
    pub fn waits_again(&mut self, id: LoopId) {
        let side = self.side(id);
        if side.state == LoopState::Recording {
            side.state = LoopState::Waiting;
        }
    }

    /// `p`, a loop's button or a stop, was pressed at run frame `run`, before
    /// the end that loop `id` has reached by now. If it was a press and no
    /// bounce, it was meant for that end, and the next press is not. If it is
    /// that loop's own button, that was all it did: it is only noted. // RT
    pub fn pressed_before_end(&mut self, id: LoopId, p: Press, run: u64) {
        let bounced = if p == Press::Loop(id) {
            self.bounced(p, run)
        } else {
            self.is_bounce(p, run)
        };
        if !bounced {
            self.side(id).ended = None;
        }
    }

    /// The loop's state. // RT
    pub fn state(&self, id: LoopId) -> LoopState {
        match id {
            LoopId::One => self.one.state,
            LoopId::Two => self.two.state,
        }
    }

    /// Whether the loop is on: the song's Play starts it. // RT
    pub fn is_on(&self, id: LoopId) -> bool {
        match id {
            LoopId::One => self.one.on,
            LoopId::Two => self.two.on,
        }
    }

    /// The engine reached a state the loop was waiting for. Anything else
    /// is ignored. // RT
    pub fn arrived(&mut self, id: LoopId, s: LoopState) {
        use LoopState::{Ending, Finishing, Playing, Recording, Stopped, Waiting};
        let side = self.side(id);
        let taken = match (side.state, s) {
            (Waiting, Recording) | (Ending, Stopped) => true,
            (Finishing, Playing) => side.then_play,
            (Finishing, Stopped) => !side.then_play,
            _ => false,
        };
        if taken {
            side.state = s;
        }
    }

    /// What is held for the loop. // RT
    fn side(&mut self, id: LoopId) -> &mut Side {
        match id {
            LoopId::One => &mut self.one,
            LoopId::Two => &mut self.two,
        }
    }

    /// Whether `p` is its button bouncing; if not, notes when it was
    /// pressed. Presses may come slightly out of order. // RT
    fn bounced(&mut self, p: Press, run: u64) -> bool {
        if self.is_bounce(p, run) {
            return true;
        }
        if let Some(last) = self.last(p) {
            // One that comes late does not turn the time back.
            *last = Some(last.map_or(run, |at| at.max(run)));
        }
        false
    }

    /// Whether `p` comes too soon after its button's last press. // RT
    fn is_bounce(&mut self, p: Press, run: u64) -> bool {
        let window = self.bounce;
        let last = self.last(p).and_then(|last| *last);
        last.is_some_and(|at| at.abs_diff(run) <= window)
    }

    /// Where the time of a button's last press is held; none for what
    /// is no button. // RT
    fn last(&mut self, p: Press) -> Option<&mut Option<u64>> {
        match p {
            Press::Loop(id) => Some(&mut self.side(id).pressed),
            Press::Clear(id) => Some(&mut self.side(id).cleared),
            Press::Stop => Some(&mut self.stopped),
            Press::ClearAll => Some(&mut self.cleared_all),
            Press::StopLoop(_) | Press::SongPlay | Press::SongStop => None,
        }
    }

    /// Whether `p` is a loop's button pressed for the end that the loop has
    /// just reached by itself. Only one press can be. // RT
    fn meant_the_end(&mut self, p: Press, run: u64) -> bool {
        let window = self.ended;
        let Press::Loop(id) = p else {
            return false;
        };
        let ended = &mut self.side(id).ended;
        let meant = ended.is_some_and(|at| at.abs_diff(run) <= window);
        if meant {
            *ended = None;
        }
        meant
    }

    /// A loop's button. What ends the other loop comes first. // RT
    fn loop_button(&mut self, id: LoopId, acts: &mut Acts) {
        use LoopState::{
            Empty, Ending, Finishing, Overdubbing, Playing, Recording, Stopped, Waiting,
        };
        let own = self.state(id);
        // Its button has nothing to do, so the other loop is left alone too.
        if own == Finishing {
            return;
        }
        let other = id.other();
        let take_turns = self.options.take_turns;
        let mut other_ended = false;
        match self.state(other) {
            Waiting => self.erase(other, acts),
            Recording => {
                self.end_recording(other, !take_turns, acts);
                self.side(other).on = !take_turns;
                other_ended = true;
            }
            _ => {}
        }
        if matches!(own, Empty | Stopped | Ending) {
            if take_turns && !other_ended {
                self.give_way(other, self.options.stop_at, acts);
            }
            self.last_started = id;
        }
        match own {
            Empty => {
                acts.add(Act::StartRecording(id));
                self.side(id).state = Waiting;
            }
            Waiting => self.erase(id, acts),
            Recording => {
                self.end_recording(id, true, acts);
                self.side(id).on = true;
            }
            // Answered above.
            Finishing => {}
            Playing => {
                acts.add(Act::OpenOverdub(id));
                self.side(id).state = Overdubbing;
            }
            Overdubbing => {
                acts.add(Act::KeepOverdub(id));
                self.side(id).state = Playing;
            }
            Ending | Stopped => {
                acts.add(if own == Ending {
                    Act::PlayOn(id)
                } else {
                    Act::PlayFromTop(id)
                });
                let side = self.side(id);
                side.state = Playing;
                side.on = true;
            }
        }
    }

    /// Stops a loop for the other in Take Turns: as the Stop column, but
    /// an overdub is kept, and an ending loop runs out as it was asked
    /// to. // RT
    fn give_way(&mut self, id: LoopId, at: StopAt, acts: &mut Acts) {
        match self.state(id) {
            LoopState::Finishing => self.end_recording(id, false, acts),
            LoopState::Playing => self.silence(id, at, acts),
            LoopState::Overdubbing => {
                acts.add(Act::KeepOverdub(id));
                self.silence(id, at, acts);
            }
            _ => {}
        }
        self.side(id).on = false;
    }

    /// The looper's Stop, for one loop. // RT
    fn stop_button(&mut self, id: LoopId, acts: &mut Acts) {
        let at = self.options.stop_at;
        match self.state(id) {
            LoopState::Empty | LoopState::Stopped => {}
            LoopState::Waiting => self.erase(id, acts),
            LoopState::Recording | LoopState::Finishing => self.end_recording(id, false, acts),
            LoopState::Playing => self.silence(id, at, acts),
            LoopState::Overdubbing => {
                acts.add(Act::DropRound(id));
                self.silence(id, at, acts);
            }
            // A second press.
            LoopState::Ending => self.silence(id, StopAt::Now, acts),
        }
        self.side(id).on = false;
    }

    /// Stops a loop that is now on a track. One that records goes on: its
    /// layer is not on that track. // RT
    fn stop_loop(&mut self, id: LoopId, acts: &mut Acts) {
        match self.state(id) {
            LoopState::Playing | LoopState::Ending => self.silence(id, StopAt::Now, acts),
            LoopState::Stopped => {}
            _ => return,
        }
        self.side(id).on = false;
    }

    /// Clear, for one loop. // RT
    fn clear_button(&mut self, id: LoopId, acts: &mut Acts) {
        if self.state(id) != LoopState::Empty {
            self.erase(id, acts);
        }
    }

    /// The song started, with With Song on. In Take Turns only the loop
    /// last started or resumed starts when both are on. // RT
    fn song_play(&mut self, acts: &mut Acts) {
        if self.options.take_turns && self.one.on && self.two.on {
            let winner = self.last_started;
            self.give_way(winner.other(), StopAt::Now, acts);
        }
        self.song_start(LoopId::One, acts);
        self.song_start(LoopId::Two, acts);
    }

    /// The song's Play, for one loop. // RT
    fn song_start(&mut self, id: LoopId, acts: &mut Acts) {
        if !self.is_on(id) {
            return;
        }
        match self.state(id) {
            LoopState::Playing | LoopState::Stopped => {}
            LoopState::Overdubbing => acts.add(Act::KeepOverdub(id)),
            _ => return,
        }
        acts.add(Act::StartWithSong(id));
        self.side(id).state = LoopState::Playing;
    }

    /// The song's Stop, for one loop, with With Song on. It leaves `on`
    /// as it was. // RT
    fn song_stop(&mut self, id: LoopId, acts: &mut Acts) {
        match self.state(id) {
            LoopState::Empty | LoopState::Stopped => {}
            LoopState::Waiting => self.erase(id, acts),
            LoopState::Recording | LoopState::Finishing => self.end_recording(id, false, acts),
            LoopState::Playing | LoopState::Ending => self.silence(id, StopAt::Now, acts),
            LoopState::Overdubbing => {
                acts.add(Act::KeepOverdub(id));
                self.silence(id, StopAt::Now, acts);
            }
        }
    }

    /// Ends the first layer. // RT
    fn end_recording(&mut self, id: LoopId, then_play: bool, acts: &mut Acts) {
        acts.add(Act::EndRecording { id, then_play });
        let side = self.side(id);
        side.state = LoopState::Finishing;
        side.then_play = then_play;
    }

    /// Stops the sound at `at`. // RT
    fn silence(&mut self, id: LoopId, at: StopAt, acts: &mut Acts) {
        acts.add(Act::Silence(id, at));
        self.side(id).state = match at {
            StopAt::Now => LoopState::Stopped,
            StopAt::LoopEnd | StopAt::Fade => LoopState::Ending,
        };
    }

    /// Empties the loop. // RT
    fn erase(&mut self, id: LoopId, acts: &mut Acts) {
        acts.add(Act::Erase(id));
        let side = self.side(id);
        side.state = LoopState::Empty;
        side.on = false;
        side.ended = None;
    }
}
