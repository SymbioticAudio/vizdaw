//! The transport state machine. It splits each block into steps at loop
//! ends and the sequence end; it never allocates. // RT

/// Transport state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlayState {
    /// Not moving.
    Stopped = 0,
    /// Playing the schedule.
    Playing = 1,
    /// Past the sequence end, letting sounds ring out.
    Tail = 2,
}

impl PlayState {
    /// From the published `u8`.
    pub fn from_u8(v: u8) -> PlayState {
        match v {
            1 => PlayState::Playing,
            2 => PlayState::Tail,
            _ => PlayState::Stopped,
        }
    }
}

/// Where playing ends without a loop. Every Play says it anew, so none
/// carries over to a later Play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayEnd<T> {
    /// At the sequence's length (a plain Play).
    #[default]
    Sequence,
    /// There, or at the sequence's length when that comes first, the loop
    /// ignored (Play Selection, plan 4f Ruling 9).
    At(T),
    /// Nowhere: it plays until Stop, the loop ignored (a record pass over
    /// a derived length, which grows with what is recorded).
    Open,
}

impl<T> PlayEnd<T> {
    /// The same end, its position through `f`. // RT
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> PlayEnd<U> {
        match self {
            PlayEnd::Sequence => PlayEnd::Sequence,
            PlayEnd::At(t) => PlayEnd::At(f(t)),
            PlayEnd::Open => PlayEnd::Open,
        }
    }

    /// The sequence's length ends playing, and the loop is obeyed. // RT
    pub fn is_sequence(&self) -> bool {
        matches!(self, PlayEnd::Sequence)
    }
}

/// One piece of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Emit entries with `from <= frame < to`; block offset of `from` is
    /// `offset`; covers `to - from` frames.
    Play {
        /// First schedule frame.
        from: u64,
        /// End schedule frame (exclusive).
        to: u64,
        /// Block offset of `from`.
        offset: u32,
    },
    /// Loop end reached at `offset`: release notes, continue at the loop
    /// start. Covers no frames.
    Wrap {
        /// Block offset.
        offset: u32,
        /// Schedule frame playback continues from.
        to: u64,
    },
    /// Sequence end reached at `offset`: release notes, play the tail.
    /// Covers no frames.
    End {
        /// Block offset.
        offset: u32,
    },
    /// Nothing to emit for `len` frames (stopped or in the tail).
    Idle {
        /// Frames covered.
        len: u32,
    },
}

impl Step {
    /// Frames this step covers.
    pub fn frames(&self) -> u32 {
        match self {
            Step::Play { from, to, .. } => u32::try_from(to - from).unwrap_or(u32::MAX),
            Step::Wrap { .. } | Step::End { .. } => 0,
            Step::Idle { len } => *len,
        }
    }
}

/// Transport position and mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transport {
    /// State.
    pub state: PlayState,
    /// Schedule frame of the next frame to play.
    pub pos: u64,
    /// Loop range `[start, end)`; ignored unless `end > start`.
    pub loop_range: Option<(u64, u64)>,
    /// Where playing ends; the loop is ignored unless it is the sequence
    /// end. Every Play sets it.
    pub end: PlayEnd<u64>,
    /// Tail length in frames.
    pub tail_frames: u64,
    /// Graph latency `L`: added to the tail, so `ended` fires only after
    /// the delay-compensated audio of the end has been heard.
    pub latency: u64,
    tail_left: u64,
    ended: bool,
}

impl Transport {
    /// A stopped transport at frame 0.
    pub fn new(tail_frames: u64) -> Transport {
        Transport {
            state: PlayState::Stopped,
            pos: 0,
            loop_range: None,
            end: PlayEnd::Sequence,
            tail_frames,
            latency: 0,
            tail_left: 0,
            ended: false,
        }
    }

    /// The loop playing obeys: the loop range when it is not empty and
    /// playing ends with the sequence. // RT
    pub fn active_loop(&self) -> Option<(u64, u64)> {
        if !self.end.is_sequence() {
            return None;
        }
        self.loop_range.filter(|(s, e)| e > s)
    }

    /// Whether `frame` lies inside the active loop, `[start, end)`. // RT
    pub fn in_active_loop(&self, frame: u64) -> bool {
        self.active_loop()
            .is_some_and(|(s, e)| (s..e).contains(&frame))
    }

    /// Sets the loop range. While playing, a playhead at or past a changed
    /// loop's end jumps to its start, as a wrap would; the result is true
    /// then (the caller re-seeks). Stopped, before the loop, with no loop
    /// left, or with the active loop unchanged (a reload re-sends it: a
    /// Play started past the end plays on, a wrap due at the end stays the
    /// wrap), the playhead stays. // RT
    pub fn set_loop_range(&mut self, range: Option<(u64, u64)>) -> bool {
        let was = self.active_loop();
        self.loop_range = range;
        if self.state != PlayState::Playing || self.active_loop() == was {
            return false;
        }
        match self.active_loop() {
            Some((s, e)) if self.pos >= e => {
                self.pos = s;
                true
            }
            _ => false,
        }
    }

    /// The frame playing ends at without a loop (`u64::MAX`: never). // RT
    fn last(&self, length: u64) -> u64 {
        match self.end {
            PlayEnd::Sequence => length,
            PlayEnd::At(e) => e.min(length),
            PlayEnd::Open => u64::MAX,
        }
    }

    /// Starts playing from `pos`, or from 0 when at or past `length` and
    /// playing ends there (a Play Selection past the sequence end ends at
    /// once; an open end plays on from `pos`). A `pos` inside the active
    /// loop stays, past `length` too: a loop range may run past the end.
    /// At the active loop's end the wrap is due: it starts at the loop's
    /// start.
    pub fn play(&mut self, length: u64) {
        if self.state == PlayState::Playing {
            return;
        }
        if let Some((s, e)) = self.active_loop()
            && self.pos == e
        {
            self.pos = s;
        }
        if self.pos >= length && self.end.is_sequence() && !self.in_active_loop(self.pos) {
            self.pos = 0;
        }
        self.state = PlayState::Playing;
    }

    /// Stops; the position is kept.
    pub fn stop(&mut self) {
        self.state = PlayState::Stopped;
    }

    /// Moves to `frame`; a transport in its tail plays again.
    pub fn locate(&mut self, frame: u64) {
        self.pos = frame;
        if self.state == PlayState::Tail {
            self.state = PlayState::Playing;
        }
    }

    /// The schedule frame the next played frame comes from (after a loop
    /// wrap that is due), or `None` unless playing before the end. // RT
    pub fn play_pos(&self, length: u64) -> Option<u64> {
        if self.state != PlayState::Playing {
            return None;
        }
        let lp = self.active_loop();
        let pos = match lp {
            Some((s, e)) if self.pos == e => s,
            _ => self.pos,
        };
        let end = match lp {
            Some((_, e)) if pos < e => e,
            _ => self.last(length),
        };
        (pos < end).then_some(pos)
    }

    /// Where playing from [`Transport::play_pos`] stops or wraps: the loop
    /// end or where playing ends. // RT
    pub fn boundary(&self, length: u64) -> Option<u64> {
        let pos = self.play_pos(length)?;
        Some(match self.active_loop() {
            Some((_, e)) if pos < e => e,
            _ => self.last(length),
        })
    }

    /// True once, after the tail finished. // RT
    pub fn take_ended(&mut self) -> bool {
        std::mem::take(&mut self.ended)
    }

    /// The next step of a block at `offset` with `remaining > 0` frames
    /// left, for a schedule `length` frames long. // RT
    pub fn next(&mut self, length: u64, offset: u32, remaining: u32) -> Step {
        match self.state {
            PlayState::Stopped => Step::Idle { len: remaining },
            PlayState::Tail => {
                let n = u64::from(remaining).min(self.tail_left);
                self.tail_left -= n;
                if self.tail_left == 0 {
                    self.state = PlayState::Stopped;
                    self.ended = true;
                }
                Step::Idle {
                    len: u32::try_from(n).unwrap_or(remaining),
                }
            }
            PlayState::Playing => {
                let lp = self.active_loop();
                if let Some((s, e)) = lp {
                    if self.pos == e {
                        self.pos = s;
                        return Step::Wrap { offset, to: s };
                    }
                }
                let end = match lp {
                    Some((_, e)) if self.pos < e => e,
                    _ => self.last(length),
                };
                if self.pos >= end {
                    self.state = PlayState::Tail;
                    self.tail_left = self.tail_frames.saturating_add(self.latency);
                    if self.tail_left == 0 {
                        self.state = PlayState::Stopped;
                        self.ended = true;
                    }
                    return Step::End { offset };
                }
                let n = (end - self.pos).min(u64::from(remaining));
                let from = self.pos;
                self.pos += n;
                Step::Play {
                    from,
                    to: self.pos,
                    offset,
                }
            }
        }
    }
}
