//! How a loop records.
//!
//! Everything recorded is read from the holding buffer: frame `k` of a
//! layer is the input that came in at the round's start + `k` + the shift.
//! So a press that comes late, and sound that comes late, need no way of
//! their own. They only move the place that is read.
//!
//! A [`Stretch`] is a piece of recording in one way of playing: the first
//! layer, or an overdub until its button is pressed again or the loop is
//! turned round. Each round of it makes one layer. The layers are written
//! one after the other, since the input comes in one after the other.

use super::memory::{CHUNK_FRAMES, Holding, LayerAudio, SharedChunk};
use super::outbox::Sending;
use super::place::{FAR, LONG_AGO, Round, Rounds, fall, rise};
use super::playback::{Enter, PIECE, ReadScratch, Scratch, Which};
use super::port::{LoadedLayer, Port};
use super::tape::{Made, Meta, Tape, Work, give_up};

/// A round of an overdub that never gets louder than this makes no layer:
/// −60 dBFS.
const SILENT: f32 = 0.001;
/// The stretches that can wait for their input to come in.
const STRETCHES: usize = 4;

/// One piece of recording.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stretch {
    number: u32,
    /// Whether it makes the loop's first layer.
    pub first: bool,
    /// The run frame at which it starts. An overdub fades in before it.
    pub open: i64,
    /// The run frame at which it ends, once known; it fades out after it.
    close: Option<i64>,
    /// The loop's rounds while it is recorded.
    rounds: Rounds,
    speed: f32,
    reversed: bool,
    /// How much later than heard the input comes in.
    shift: i64,
    /// The run frame from which the next layer is to be made.
    next: i64,
    /// Whether the loop has since been given other rounds.
    turned: bool,
    /// The first layer's length, once known.
    pub frames: Option<i64>,
}

impl Stretch {
    /// The start of the round that run frame `at` is in. // RT
    pub fn round_start(&self, at: i64) -> i64 {
        self.rounds.round_at(at).start
    }

    /// Whether it is recorded with Half on. // RT
    pub fn is_half(&self) -> bool {
        self.speed == 2.0
    }

    /// The gain of the input at run frame `at`. // RT
    fn gain(&self, at: i64, fade: i64) -> f32 {
        let opening = if self.first {
            1.0
        } else {
            rise(at - self.open + fade, fade)
        };
        opening * self.close.map_or(1.0, |close| fall(at - close, fade))
    }

    /// What it records at run frame `at`. // RT
    fn input(&self, at: i64, fade: i64, holding: &Holding) -> (f32, f32) {
        let gain = self.gain(at, fade);
        let run = u64::try_from(at + self.shift);
        match run.ok().and_then(|run| holding.at(run)) {
            Some((l, r)) => (l * gain, r * gain),
            None => (0.0, 0.0),
        }
    }
}

/// The layer being recorded.
pub(super) struct Fresh {
    pub layer: LoadedLayer,
    pub meta: Meta,
    /// The next frame to write.
    at: i64,
    /// Frames before this one were written, and are to be written again.
    written: i64,
    /// Whether the end, or a part of it, is written as it came in: its join
    /// is made once all of it is in.
    raw: bool,
}

/// What came in just before a round began: the round's last frames are
/// blended into it.
struct Before {
    left: Box<[f32]>,
    right: Box<[f32]>,
    /// The round's first run frame, and the stretch it was recorded in: two
    /// overdubs may lie in one round.
    round: i64,
    stretch: u32,
    /// The loudest in it.
    peak: f32,
    /// The run frame until which it is played, if its layer was whole only
    /// as it came in.
    played: i64,
    /// Whether a sound was held over the round's start, once that is known.
    held: Option<bool>,
    /// If so, what came in before the round, for as long as a long join is.
    long_left: Box<[f32]>,
    long_right: Box<[f32]>,
}

impl Before {
    /// Allocates.
    fn new(fade: usize, long: usize) -> Before {
        Before {
            held: None,
            long_left: vec![0.0; long].into_boxed_slice(),
            long_right: vec![0.0; long].into_boxed_slice(),
            left: vec![0.0; fade].into_boxed_slice(),
            right: vec![0.0; fade].into_boxed_slice(),
            round: LONG_AGO,
            stretch: 0,
            peak: 0.0,
            played: LONG_AGO,
        }
    }

    /// Takes what `stretch` has before `round`. // RT
    fn fill(&mut self, stretch: &Stretch, round: i64, fade: i64, holding: &Holding) {
        self.round = round;
        self.stretch = stretch.number;
        self.peak = 0.0;
        self.played = LONG_AGO;
        self.held = None;
        let sides = self.left.iter_mut().zip(self.right.iter_mut());
        for (i, (l, r)) in sides.enumerate() {
            (*l, *r) = stretch.input(round - fade + i as i64, fade, holding);
            self.peak = self.peak.max(l.abs()).max(r.abs());
        }
    }

    /// Finds out whether a sound is held over the round's start, once
    /// enough is in. // RT
    fn judge(&mut self, stretch: &Stretch, holding: &Holding) {
        if self.held.is_some() {
            return;
        }
        let start = self.round + stretch.shift;
        let Some(held) = holding.levels.held(start, true) else {
            return;
        };
        // An overdub that opens within the round has silence before it.
        let held = held && stretch.open <= self.round;
        self.held = Some(held);
        let first = u64::try_from(start - self.long_left.len() as i64);
        if let (true, Ok(first)) = (held, first) {
            holding.read_run(first, &mut self.long_left, &mut self.long_right);
        }
    }

    /// Whether it belongs to the layer recorded in this round and
    /// stretch. // RT
    fn is_of(&self, round: i64, stretch: u32) -> bool {
        self.round == round && self.stretch == stretch
    }

    /// Blends frame `i` of a round's last frames into the round's
    /// start. // RT
    fn blend(&self, i: i64, fade: i64, (l, r): (f32, f32)) -> (f32, f32) {
        let place = usize::try_from(i).unwrap_or(usize::MAX);
        let (Some(a), Some(b)) = (self.left.get(place), self.right.get(place)) else {
            return (l, r);
        };
        let (out, into) = (fall(i, fade), rise(i, fade));
        (l * out + a * into, r * out + b * into)
    }
}

/// A loop's recording.
pub(super) struct Capture {
    /// Oldest first; the layer being written belongs to the first.
    stretches: [Option<Stretch>; STRETCHES],
    pub fresh: Option<Fresh>,
    /// For the newest layer, then for the one before it, which a late press
    /// may bring back, then for others that still come in.
    before: [Before; 4],
    /// The audio for the first layer, until its beat.
    hand: Option<LayerAudio>,
    /// Chunks kept back, so that a layer's last 5 ms can always be written.
    /// They may lie in two chunks.
    spare: [Option<SharedChunk>; 2],
    /// The next stretch's number.
    number: u32,
    /// The gains of a long join: into the start, and out of the end.
    rises: Box<[f32]>,
    falls: Box<[f32]>,
    /// The run frame at which the last layer was whole: only then does the
    /// next one begin to be written.
    whole: i64,
}

/// How far recording came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Progress {
    /// All input so far is written.
    UpToDate,
    /// The memory is used up. Recording is to end at `close`.
    Full {
        /// The run frame. For a first layer, the first that is not written.
        close: i64,
    },
}

impl Capture {
    /// Nothing recorded, with fades of `fade` frames and long joins of
    /// `long`. Allocates.
    pub fn new(fade: usize, long: usize) -> Capture {
        Capture {
            stretches: [None; STRETCHES],
            fresh: None,
            before: [(); 4].map(|()| Before::new(fade, long)),
            hand: None,
            spare: [None, None],
            number: 0,
            rises: (0..long as i64).map(|i| rise(i, long as i64)).collect(),
            falls: (0..long as i64).map(|i| fall(i, long as i64)).collect(),
            whole: 0,
        }
    }

    /// The first layer's stretch, while that is being recorded. // RT
    pub fn first(&self) -> Option<&Stretch> {
        self.stretches.iter().flatten().find(|s| s.first)
    }

    /// The most the input of a stretch comes in late. // RT
    pub fn shift(&self) -> i64 {
        let shifts = self.stretches.iter().flatten().map(|s| s.shift);
        shifts.max().unwrap_or(0)
    }

    /// The overdub that is being played. // RT
    fn open(&mut self) -> Option<&mut Stretch> {
        let last = self.stretches.iter_mut().flatten().last();
        last.filter(|s| !s.first && s.close.is_none())
    }

    /// Adds a stretch after the others. With no place for it, the newest
    /// goes on in its stead. // RT
    fn add(&mut self, stretch: Stretch) {
        let place = self.stretches.iter_mut().find(|s| s.is_none());
        if let Some(place) = place {
            *place = Some(Stretch {
                number: self.number,
                ..stretch
            });
            self.number = self.number.wrapping_add(1);
        } else if let Some(newest) = self.stretches.iter_mut().flatten().last() {
            newest.close = stretch.close;
        }
    }

    /// Lets the oldest stretch go. // RT
    fn next_stretch(&mut self) {
        if let Some(first) = self.stretches.first_mut() {
            *first = None;
        }
        self.stretches.rotate_left(1);
    }

    /// Makes sure of the chunks kept back. // RT
    pub fn keep_spare(&mut self, port: &mut dyn Port) -> bool {
        for spare in &mut self.spare {
            if spare.is_none() {
                *spare = port.chunk();
            }
        }
        self.spare.iter().all(Option::is_some)
    }

    /// The newest stretch. // RT
    pub fn newest(&self) -> Option<&Stretch> {
        self.stretches.iter().flatten().last()
    }

    /// How late the newest stretch's input comes in. // RT
    pub fn newest_shift(&self) -> i64 {
        self.newest().map_or(0, |s| s.shift)
    }

    /// Whether the stretch being written has been ended already, though not
    /// all of its input is in. // RT
    pub fn writes_closed(&self) -> bool {
        let first = self.stretches.first().copied().flatten();
        first.is_some_and(|s| s.close.is_some())
    }

    /// Whether a stretch that has been played to its end still waits for its
    /// input: an overdub that is closed, or, if the first layer's end is
    /// reached (`ended`), that. // RT
    pub fn writes_ended(&self, ended: bool) -> bool {
        let mut stretches = self.stretches.iter().flatten();
        stretches.any(|s| if s.first { ended } else { s.close.is_some() })
    }

    /// Room for what came in before the next layer, now the first: the oldest
    /// that is played no more at run frame `now`. // RT
    fn next_before(&mut self, now: i64) -> &mut Before {
        let oldest = self.before.iter().rposition(|b| b.played <= now);
        if let Some(to_it) = self.before.get_mut(..=oldest.unwrap_or(3).max(1)) {
            to_it.rotate_right(1);
        }
        let [first, ..] = &mut self.before;
        first
    }

    /// Gives what came in before the round of layer `meta`: `n` of its 5 ms
    /// from the `first`th on. // RT
    pub fn read_before(&self, meta: &Meta, first: i64, n: usize, to: &mut ReadScratch) {
        let (left, right) = (to.left.iter_mut().take(n), to.right.iter_mut().take(n));

        let before = self
            .before
            .iter()
            .find(|b| b.is_of(meta.round, meta.stretch));
        for (i, (l, r)) in left.zip(right).enumerate() {
            let place = usize::try_from(first + i as i64).ok();
            let get = |side: &[f32]| place.and_then(|p| side.get(p)).copied().unwrap_or(0.0);
            (*l, *r) = before.map_or((0.0, 0.0), |b| (get(&b.left), get(&b.right)));
        }
    }
}

/// How far one layer came.
enum Written {
    UpToDate,
    Whole,
    Full(i64),
}

impl Tape {
    /// Gets ready to record the first layer from run frame `start`, with
    /// `audio` to write to. // RT
    pub fn record_first(&mut self, start: i64, shift: i64, audio: LayerAudio) {
        self.capture.hand = Some(audio);
        self.capture.add(Stretch {
            number: 0,
            first: true,
            open: start,
            close: None,
            rounds: Rounds::none(),
            speed: if self.half { 2.0 } else { 1.0 },
            reversed: self.reverse,
            shift,
            next: start,
            turned: false,
            frames: None,
        });
    }

    /// Moves the start of a first layer that has not begun. // RT
    pub fn move_first(&mut self, by: i64) {
        for s in self.capture.stretches.iter_mut().flatten() {
            s.open += by;
            s.next += by;
        }
    }

    /// Settles the loop's length: the first layer is `frames` long, exactly
    /// `exact`. May be called again with another length before the loop
    /// plays. The part after the end is cut off, and the end blended into
    /// the start. // RT
    pub fn end_first(&mut self, frames: i64, exact: f64, made: Made, scratch: &mut Scratch) {
        let fade = self.fade;
        let Some(stretch) = self.capture.stretches.first_mut() else {
            return;
        };
        let Some(stretch) = stretch.as_mut().filter(|s| s.first) else {
            return;
        };
        let was = stretch.frames.replace(frames);
        let long = self.long;
        let stretch = *stretch;
        let speed = f64::from(stretch.speed);
        self.made = made;
        self.rounds = Rounds {
            start: stretch.open,
            exact: exact / speed,
            // Its first round to play begins where the layer ends.
            base: speed as i64,
            half: self.half,
        };
        let Some(fresh) = &mut self.capture.fresh else {
            return;
        };
        fresh.meta.frames = frames;
        fresh.meta.round_end = stretch.open + frames;
        let tail = frames - fade;
        let [before, ..] = &self.capture.before;
        let may_hold = may_hold(&stretch, &fresh.meta, before, fade, long);
        if !fresh.raw && was.is_some_and(|was| was - fade < fresh.at.min(frames)) {
            // The end is blended already, for the length before. It is only
            // just in: write it again.
            fresh.at = fresh.at.min(tail);
            return;
        }
        // The input there may be too old to be read again; the layer has it.
        let audio = &mut fresh.layer.audio;
        fresh.raw = may_hold && fresh.at > tail;
        if !may_hold {
            join_short(audio, before, (tail, frames.min(fresh.at)), scratch);
        }
        if fresh.at > frames {
            fresh.at = frames;
            audio.shorten(frames.unsigned_abs());
        }
    }

    /// Stops the first layer's sound at run frame `close`, before its end:
    /// silence follows. // RT
    pub fn cut_first(&mut self, close: i64) {
        if let Some(s) = self.capture.stretches.iter_mut().flatten().next() {
            s.close = Some(s.close.map_or(close, |was| was.min(close)));
        }
        let long = self.long;
        if let Some(fresh) = &mut self.capture.fresh {
            fresh.rewrite_from(close, long);
        }
    }

    /// Starts an overdub at run frame `open`. // RT
    pub fn open_overdub(&mut self, open: i64, shift: i64) {
        self.capture.add(Stretch {
            number: 0,
            first: false,
            open,
            close: None,
            rounds: self.rounds,
            speed: if self.rounds.half { 2.0 } else { 1.0 },
            reversed: self.reverse,
            shift,
            next: open,
            turned: false,
            frames: None,
        });
    }

    /// The loop was given other rounds: an overdub ends in the old ones and
    /// goes on in the new. // RT
    pub fn reopen(&mut self, w: &mut Work) {
        let open = self.capture.open().map(|s| (s.open, s.shift));
        if open.is_some() {
            self.close_overdub(w.now, w);
        }
        for s in self.capture.stretches.iter_mut().flatten() {
            s.turned = true;
        }
        if let Some((open, shift)) = open {
            self.open_overdub(open.max(w.now), shift);
        }
    }

    /// Ends the overdub at run frame `close` and keeps what it has. If it
    /// has gone on since, that is taken back. // RT
    pub fn close_overdub(&mut self, close: i64, w: &mut Work) {
        let Some(stretch) = self.capture.open() else {
            return;
        };
        stretch.close = Some(close);
        let stretch = *stretch;
        self.take_back(&stretch, close, w);
        if close <= stretch.open {
            self.forget_newest();
            return;
        }
        // The round that `close` is in may be finished already.
        if self.capture.fresh.is_none() {
            let last = self
                .newest()
                .filter(|m| m.stretch == stretch.number && !m.announced && m.round_end > close);
            if let Some((layer, meta)) = last.and_then(|_| self.lift_newest(w)) {
                let at = meta.frames;
                // Its sound was faded out just now.
                let mut meta = meta;
                meta.come_back(w.now, self.fade);
                self.recall_before(&stretch, meta.round, w.now, w.holding);
                self.capture.fresh = Some(Fresh {
                    layer,
                    meta,
                    at,
                    written: at,
                    raw: false,
                });
            }
        }
        self.rewrite_fresh(&stretch, close, w);
    }

    /// Writes the layer being recorded in `stretch` again from run frame
    /// `close`, where the stretch now ends. // RT
    fn rewrite_fresh(&mut self, stretch: &Stretch, close: i64, w: &mut Work) {
        let past = |f: &Fresh| f.meta.stretch == stretch.number && f.at > close - f.meta.round;
        if self.capture.fresh.as_ref().is_some_and(past) {
            // In a short loop it may sound already.
            self.fade_out(Which::Fresh, w.now, w.scratch);
            let (fade, long) = (self.fade, self.long);
            if let Some(fresh) = &mut self.capture.fresh {
                fresh.meta.come_back(w.now, fade);
                fresh.rewrite_from(close, long);
            }
        }
    }

    /// The memory ran out for an overdub that has been ended, while its
    /// input still came in: it ends at run frame `close` instead, or goes if
    /// that leaves nothing. // RT
    pub fn cut_short(&mut self, close: i64, w: &mut Work) {
        let first = self.capture.stretches.first_mut();
        let Some(stretch) = first.and_then(Option::as_mut) else {
            return;
        };
        let close = stretch.close.map_or(close, |was| was.min(close));
        stretch.close = Some(close);
        let stretch = *stretch;
        self.take_back(&stretch, close, w);
        if close <= stretch.open {
            self.capture.next_stretch();
            return;
        }
        self.rewrite_fresh(&stretch, close, w);
    }

    /// Ends the overdub and drops the round that run frame `at` is in. The
    /// rounds before are kept. // RT
    pub fn drop_round(&mut self, at: i64, w: &mut Work) {
        let Some(stretch) = self.capture.open() else {
            return;
        };
        let round = stretch.rounds.round_at(at.max(stretch.open)).start;
        stretch.close = Some(round);
        let stretch = *stretch;
        self.take_back(&stretch, round, w);
        if round <= stretch.open {
            self.forget_newest();
        }
    }

    /// Lets go of the layers of `stretch` whose round begins at `from` or
    /// later, or all of them if it only opened then. // RT
    fn take_back(&mut self, stretch: &Stretch, from: i64, w: &mut Work) {
        let of =
            |m: &Meta| m.stretch == stretch.number && (m.round >= from || from <= stretch.open);
        if self.capture.fresh.as_ref().is_some_and(|f| of(&f.meta)) {
            self.fade_out(Which::Fresh, w.now, w.scratch);
            self.drop_fresh(w);
        }
        while self.newest().is_some_and(|m| !m.announced && of(&m)) {
            let Some((layer, meta)) = self.lift_newest(w) else {
                break;
            };
            give_up(layer.audio, &meta, w.out);
        }
    }

    /// Removes the newest stretch. // RT
    fn forget_newest(&mut self) {
        let newest = self.capture.stretches.iter_mut().rev();
        if let Some(newest) = newest.into_iter().find(|s| s.is_some()) {
            *newest = None;
        }
    }

    /// Lets go of the layer being recorded. // RT
    fn drop_fresh(&mut self, w: &mut Work) {
        if let Some(fresh) = self.capture.fresh.take() {
            give_up(fresh.layer.audio, &fresh.meta, w.out);
        }
    }

    /// Ends all recording; what is not finished is dropped. // RT
    pub fn drop_capture(&mut self, w: &mut Work) {
        self.drop_fresh(w);
        if let Some(audio) = self.capture.hand.take() {
            w.out.put(super::outbox::News::None, audio);
        }
        self.capture.stretches = [None; STRETCHES];
    }

    /// Puts back what came in before an earlier round. // RT
    fn recall_before(&mut self, stretch: &Stretch, round: i64, now: i64, holding: &Holding) {
        let all = &mut self.capture.before;
        if let Some(i) = all.iter().position(|b| b.is_of(round, stretch.number)) {
            if let Some(to_it) = all.get_mut(..=i) {
                to_it.rotate_right(1);
            }
            return;
        }
        // More than one round back: the loop is short, so the holding buffer
        // still has it.
        let before = self.capture.next_before(now);
        before.fill(stretch, round, self.fade, holding);
    }

    /// Records the input that came in before run frame `until`. // RT
    pub fn record(&mut self, until: i64, w: &mut Work, port: &mut dyn Port) -> Progress {
        loop {
            if self.capture.fresh.is_none() {
                match self.begin_layer(until, w, port) {
                    Written::UpToDate => return Progress::UpToDate,
                    Written::Full(close) => return Progress::Full { close },
                    Written::Whole => {}
                }
            }
            match self.write_layer(until, w, port) {
                Written::UpToDate => return Progress::UpToDate,
                Written::Full(close) => return Progress::Full { close },
                Written::Whole => self.finish_layer(w),
            }
        }
    }

    /// Makes the next layer, if its first frame is in: then `Whole`. // RT
    fn begin_layer(&mut self, until: i64, w: &mut Work, port: &mut dyn Port) -> Written {
        // The next stretch that still has a round to record.
        let (stretch, round) = loop {
            let Some(Some(stretch)) = self.capture.stretches.first().copied() else {
                return Written::UpToDate;
            };
            if stretch.first {
                let len = stretch.frames.unwrap_or(FAR);
                let start = stretch.open;
                break (
                    stretch,
                    Round {
                        index: 0,
                        start,
                        len,
                    },
                );
            }
            let round = stretch.rounds.round_at(stretch.next);
            let left = |close| round.start < close && stretch.open < close;
            if stretch.close.is_none_or(left) {
                break (stretch, round);
            }
            self.capture.next_stretch();
        };
        let at = if stretch.first {
            0
        } else {
            (stretch.open - self.fade - round.start).max(0)
        };
        if round.start + at + stretch.shift >= until {
            return Written::UpToDate;
        }
        let full = Written::Full(round.start.max(stretch.open));
        if !self.capture.keep_spare(port) {
            return full;
        }
        let audio = match self.capture.hand.take() {
            Some(audio) => audio,
            None if self.shown < self.layers.len() && w.out.has_room() => match port.layer() {
                Some(audio) => audio,
                None => return full,
            },
            None => return full,
        };
        let frames = if stretch.first {
            round.len
        } else {
            super::place::layer_frames(stretch.rounds.exact, f64::from(stretch.speed))
        };
        // It begins as its first frame comes in, as the layer before it is
        // whole, or at a press that came late: not with the piece.
        let first_in = round.start + at + stretch.shift;
        let now = w.now.max(first_in).max(self.capture.whole);
        let repeats = self.repeats_from(&stretch, &round);
        // A loop that waits for its beat has all its layers wait.
        let waits = self.voice.map_or(now, |v| v.from);
        let from = repeats.max(now).max(waits);
        let first = from == repeats && self.as_played(&stretch) && from - now >= self.fade;
        // What comes in ahead of this is still to be played in this piece.
        let before = self.capture.next_before(w.now);
        before.fill(&stretch, round.start, self.fade, w.holding);
        let lead = Some(before.peak);
        let meta = Meta {
            layer: self.number(),
            stretch: stretch.number,
            round: round.start,
            round_end: round.end(),
            frames,
            from,
            enter: if first { Enter::First } else { Enter::Soft },
            lead,
            long: false,
            loud: None,
            due: 0,
            announced: false,
            sending: Sending::default(),
            facts: self.facts(stretch.first, stretch.speed, stretch.reversed),
        };
        self.capture.fresh = Some(Fresh {
            layer: LoadedLayer {
                audio,
                speed: stretch.speed,
                reversed: stretch.reversed,
            },
            meta,
            at,
            written: 0,
            raw: false,
        });
        Written::Whole
    }

    /// Whether the loop still plays as it did while `stretch` was
    /// recorded. // RT
    fn as_played(&self, stretch: &Stretch) -> bool {
        !stretch.turned
            && stretch.reversed == self.reverse
            && (self.rounds.half || !stretch.is_half())
    }

    /// The run frame from which a layer recorded in `round` may sound,
    /// though its end is still coming in. // RT
    fn repeats_from(&self, stretch: &Stretch, round: &Round) -> i64 {
        if self.as_played(stretch) {
            // The place that plays stays behind the place that is written,
            // by enough to write a fade out ahead.
            let ready = round.start + stretch.shift + self.fade;
            let after = if stretch.first { round.end() } else { ready };
            self.rounds.next_start(ready.max(after))
        } else {
            // Any place may be next: all of it must be in.
            let closed = stretch.close.filter(|close| *close < round.end());
            closed.map_or(round.end(), |close| close + self.fade) + stretch.shift
        }
    }

    /// Times the layer being recorded for a loop that starts at run frame
    /// `from`. // RT
    pub fn time_fresh(&mut self, from: i64, w: &mut Work) {
        let Some(Some(stretch)) = self.capture.stretches.first().copied() else {
            return;
        };
        let Some(meta) = self.capture.fresh.as_ref().map(|f| f.meta) else {
            return;
        };
        let round = Round {
            index: 0,
            start: meta.round,
            len: meta.round_end - meta.round,
        };
        let own = self.repeats_from(&stretch, &round);
        let from = own.max(from);
        let in_place = self.as_played(&stretch) && self.rounds.round_at(from).start == from;
        let enter = match &self.capture.fresh {
            _ if !in_place => Enter::Soft,
            _ if from - w.now >= self.fade => Enter::First,
            // Its first 5 ms are in.
            Some(f) if f.at >= self.fade => self.enter(&f.layer, &f.meta, (from, w.now), w.scratch),
            _ => Enter::Soft,
        };
        if let Some(fresh) = &mut self.capture.fresh {
            fresh.meta.from = from;
            fresh.meta.enter = enter;
        }
    }

    /// Writes the layer as far as its input is in. // RT
    fn write_layer(&mut self, until: i64, w: &mut Work, port: &mut dyn Port) -> Written {
        const CHUNK: i64 = CHUNK_FRAMES as i64;
        let (fade, long) = (self.fade, self.long);
        let capture = &mut self.capture;
        let (Some(Some(stretch)), Some(fresh)) =
            (capture.stretches.first().copied(), &mut capture.fresh)
        else {
            return Written::UpToDate;
        };
        let [before, ..] = &mut capture.before;
        before.judge(&stretch, w.holding);
        let may_hold = may_hold(&stretch, &fresh.meta, before, fade, long);
        let audio = &mut fresh.layer.audio;
        let frames = fresh.meta.frames;
        let known = !stretch.first || stretch.frames.is_some();
        let tail = if known { frames - fade } else { i64::MAX };
        // Where the fade after the end is over, and nothing more is played.
        let quiet = stretch.close.map(|c| c + fade - fresh.meta.round);
        if fresh.raw && !may_hold {
            // It was ended before its end: that gets a short join after all.
            fresh.written = fresh.written.max(fresh.at);
            fresh.at = fresh.at.min(tail);
            fresh.raw = false;
        }
        loop {
            if let Some(quiet) = quiet.filter(|q| known && fresh.at >= *q.max(&fresh.written)) {
                if before.peak > 0.0 {
                    fresh.at = fresh.at.max(tail);
                } else {
                    let end = quiet.min(frames);
                    audio.shorten(end.unsigned_abs());
                    let whole = fresh.meta.round + end + stretch.shift;
                    capture.whole = capture.whole.max(whole);
                    fresh.meta.frames = if stretch.first { frames } else { end };
                    return Written::Whole;
                }
            }
            if fresh.at >= frames {
                if fresh.raw {
                    let end = fresh.meta.round + stretch.shift + frames;
                    if w.holding.levels.held(end, false) == Some(true) {
                        let gains = (&*capture.rises, &*capture.falls);
                        join_long(audio, before, gains, frames, w.scratch);
                        fresh.meta.long = true;
                    } else {
                        join_short(audio, before, (tail, frames), w.scratch);
                    }
                    fresh.raw = false;
                }
                let end = quiet.map_or(frames, |quiet| quiet.min(frames));
                let whole = fresh.meta.round + end + stretch.shift;
                capture.whole = capture.whole.max(whole);
                return Written::Whole;
            }
            let run = fresh.meta.round + fresh.at;
            let past_quiet = quiet.is_some_and(|q| fresh.at >= q);
            let mut ready = if past_quiet {
                // Silence need not come in.
                frames - fresh.at
            } else {
                let ready = until - stretch.shift - run;
                quiet.map_or(ready, |q| ready.min(q - fresh.at))
            };
            if past_quiet && fresh.at < fresh.written {
                ready = ready.min(fresh.written - fresh.at);
            }
            let ready = ready
                .min(frames - fresh.at)
                .min(CHUNK - fresh.at % CHUNK)
                .min(PIECE as i64);
            if ready <= 0 {
                return Written::UpToDate;
            }
            let index = usize::try_from(fresh.at / CHUNK).unwrap_or(usize::MAX);
            if audio.chunk(index).is_none() {
                let mut chunk = None;
                // The last 5 ms are always written: silence before them can
                // be left out, but not the way back to the start.
                let last = known && fresh.at / CHUNK >= tail / CHUNK;
                if index < audio.places() {
                    chunk = port.chunk();
                    if stretch.close.is_some() && last && chunk.is_none() {
                        chunk = capture.spare.iter_mut().find_map(Option::take);
                    }
                }
                match chunk {
                    Some(chunk) => {
                        if let Err(chunk) = audio.give_at(index, chunk) {
                            // Not reached: the place is there and empty.
                            std::mem::forget(chunk);
                        }
                    }
                    // Nothing is lost but silence.
                    None if past_quiet => {}
                    None if stretch.first && stretch.close.is_none() => {
                        return Written::Full(run);
                    }
                    None => {
                        // Early enough to fade out in the memory there is.
                        return Written::Full((run - fade).max(fresh.meta.round));
                    }
                }
            }
            let n = ready.unsigned_abs() as usize;
            let left = w.scratch.left.get_mut(..n).unwrap_or_default();
            let right = w.scratch.right.get_mut(..n).unwrap_or_default();
            for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                let at = fresh.at + i as i64;
                let mut sound = stretch.input(fresh.meta.round + at, fade, w.holding);
                let loud = sound.0.abs().max(sound.1.abs()) >= SILENT;
                if loud && fresh.meta.loud.is_none() {
                    fresh.meta.loud = Some(at);
                }
                if at >= tail && !may_hold {
                    sound = before.blend(at - tail, fade, sound);
                }
                (*l, *r) = sound;
            }
            audio.write_run(fresh.at.unsigned_abs(), left, right);
            fresh.at += ready;
            fresh.raw |= may_hold && fresh.at > tail;
        }
    }

    /// The layer being recorded is whole: it joins the others, unless it is
    /// silent. // RT
    fn finish_layer(&mut self, w: &mut Work) {
        let Some(Fresh {
            layer, mut meta, ..
        }) = self.capture.fresh.take()
        else {
            return;
        };
        if w.now.max(self.capture.whole) <= meta.from - self.fade {
            // All of it is in before it is needed.
            meta.enter = Enter::Ahead;
        } else if meta.enter == Enter::First {
            let [before, ..] = &mut self.capture.before;
            before.played = meta.from;
        }
        if meta.facts.first {
            self.capture.next_stretch();
        } else if let Some(Some(stretch)) = self.capture.stretches.first_mut() {
            stretch.next = meta.round_end;
        }
        if meta.facts.first || meta.loud.is_some() {
            let facts = self.facts(meta.facts.first, layer.speed, layer.reversed);
            self.add_layer(layer, Meta { facts, ..meta }, w);
        } else {
            give_up(layer.audio, &meta, w.out);
        }
    }

    /// Sends the chunks of the layer being recorded that no press can
    /// change any more: none from after run frame `settled`. // RT
    pub fn send_fresh(&mut self, settled: i64, port: &mut dyn Port) -> bool {
        let unit = self.unit;
        let Some(Some(stretch)) = self.capture.stretches.first() else {
            return true;
        };
        let Some(fresh) = &mut self.capture.fresh else {
            return true;
        };
        // What the join at its end may still change.
        let [before, ..] = &self.capture.before;
        let join = if before.held == Some(false) {
            self.fade
        } else {
            self.long
        };
        let played = settled - stretch.shift - fresh.meta.round;
        let mut limit = played.min(fresh.at).min(fresh.meta.frames - join);
        if stretch.first {
            // The loop may still be cut to fewer bars or beats.
            if unit > 0.0 {
                let units = (played as f64 / unit).floor().max(1.0);
                limit = limit.min((units * unit) as i64);
            }
            limit = limit.min(played) - join;
        }
        let layer = fresh.meta.layer;
        let audio = &fresh.layer.audio;
        fresh.meta.sending.send(audio, layer, limit, false, port)
    }
}

/// Whether the end of the layer being recorded may get a long join: a sound
/// is held over its start, the loop is long enough, and it is recorded to its
/// end. // RT
fn may_hold(stretch: &Stretch, meta: &Meta, before: &Before, fade: i64, long: i64) -> bool {
    let known = !stretch.first || stretch.frames.is_some();
    if !known || before.held != Some(true) || meta.frames < 6 * long {
        return false;
    }
    let end = meta.round_end.min(meta.round + meta.frames);
    if stretch.close.is_some_and(|close| close < end) {
        return false;
    }
    // The layer first plays a round or more after it was recorded. With a
    // large shift its end may come in only just before that, and the join
    // must be made before it is played.
    let rounds = (stretch.shift + fade - 1).div_euclid(meta.frames) + 1;
    rounds.max(1) * meta.frames - stretch.shift >= long + 2 * fade
}

/// Blends the last 5 ms of a layer, which begin at frame `tail`, into its
/// start, as far as frame `end`. // RT
fn join_short(
    audio: &mut LayerAudio,
    before: &Before,
    (tail, end): (i64, i64),
    scratch: &mut Scratch,
) {
    let fade = before.left.len() as i64;
    let mut at = tail;
    while at < end {
        let n = usize::try_from(end - at).map_or(PIECE, |n| n.min(PIECE));
        let left = scratch.left.get_mut(..n).unwrap_or_default();
        let right = scratch.right.get_mut(..n).unwrap_or_default();
        audio.read_run(at.unsigned_abs(), left, right);
        for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            (*l, *r) = before.blend(at - tail + i as i64, fade, (*l, *r));
        }
        audio.write_run(at.unsigned_abs(), left, right);
        at += n as i64;
    }
}

/// Blends the last 100 ms of a layer of `frames` frames into its start: they
/// fade out while what came in before the round fades in.
///
/// Fades of equal power keep the level of two sounds that have nothing in
/// common. Held sounds are partly alike, and what is alike adds up to more,
/// so the gains are lowered by as much as the two match. // RT
fn join_long(
    audio: &mut LayerAudio,
    before: &Before,
    (rises, falls): (&[f32], &[f32]),
    frames: i64,
    scratch: &mut Scratch,
) {
    let first = (frames - rises.len() as i64).unsigned_abs();
    let alike = alike(audio, before, first, scratch);
    let mut at = first;
    let falls = falls.chunks(PIECE);
    let sides = before.long_left.chunks(PIECE);
    let sides = sides.zip(before.long_right.chunks(PIECE));
    for ((into, out), (l, r)) in rises.chunks(PIECE).zip(falls).zip(sides) {
        let left = scratch.left.get_mut(..into.len()).unwrap_or_default();
        let right = scratch.right.get_mut(..into.len()).unwrap_or_default();
        audio.read_run(at, left, right);
        for (side, from) in [(&mut *left, l), (&mut *right, r)] {
            let gains = into.iter().zip(out);
            for ((s, from), (into, out)) in side.iter_mut().zip(from).zip(gains) {
                let level = (1.0 + alike * 2.0 * into * out).sqrt();
                *s = (*s * out + from * into) / level;
            }
        }
        audio.write_run(at, left, right);
        at += into.len() as u64;
    }
}

/// The sum of the products of each two samples. // RT
fn product(a: &[f32], b: &[f32]) -> f64 {
    // Eight sums side by side, which is much faster than one.
    let mut sums = [0.0f32; 8];
    let (eights, others) = (a.chunks_exact(8), b.chunks_exact(8));
    let left = eights.remainder().iter().zip(others.remainder());
    let left: f32 = left.map(|(a, b)| a * b).sum();
    for (a, b) in eights.zip(others) {
        for ((sum, a), b) in sums.iter_mut().zip(a).zip(b) {
            *sum += a * b;
        }
    }
    f64::from(sums.iter().sum::<f32>() + left)
}

/// How much the end of a layer, from frame `at` on, is like what came in
/// before the round: from 0, not at all, to 1, the same but for its
/// level. // RT
fn alike(audio: &LayerAudio, before: &Before, mut at: u64, scratch: &mut Scratch) -> f32 {
    let (mut both, mut end, mut start) = (0.0f64, 0.0f64, 0.0f64);
    let sides = before.long_left.chunks(PIECE);
    for (l, r) in sides.zip(before.long_right.chunks(PIECE)) {
        let left = scratch.left.get_mut(..l.len()).unwrap_or_default();
        let right = scratch.right.get_mut(..l.len()).unwrap_or_default();
        audio.read_run(at, left, right);
        for (side, from) in [(&*left, l), (&*right, r)] {
            both += product(side, from);
            end += product(side, side);
            start += product(from, from);
        }
        at += l.len() as u64;
    }
    let most = (end * start).sqrt();
    if most > 0.0 {
        (both / most).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

impl Fresh {
    /// Goes back to run frame `close`, if it is past it: from there on the
    /// layer is written again, and all of a join of `long` frames. // RT
    fn rewrite_from(&mut self, close: i64, long: i64) {
        let mut at = (close - self.meta.round).max(0);
        if self.meta.long {
            at = at.min(self.meta.frames - long);
            self.meta.long = false;
        }
        if self.at > at {
            self.written = self.written.max(self.at);
            self.at = at;
            self.meta.loud = self.meta.loud.filter(|loud| *loud < at);
        }
    }
}
