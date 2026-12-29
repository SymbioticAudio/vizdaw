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
use super::place::{FAR, Round, Rounds, fall, rise};
use super::playback::{PIECE, Which};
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
}

/// What came in just before a round began: the round's last frames are
/// blended into it.
struct Before {
    left: Box<[f32]>,
    right: Box<[f32]>,
    /// The round's first run frame.
    round: i64,
    /// Whether there is any sound in it.
    any: bool,
}

impl Before {
    /// Allocates.
    fn new(fade: usize) -> Before {
        Before {
            left: vec![0.0; fade].into_boxed_slice(),
            right: vec![0.0; fade].into_boxed_slice(),
            round: i64::MIN,
            any: false,
        }
    }

    /// Takes what `stretch` has before `round`. // RT
    fn fill(&mut self, stretch: &Stretch, round: i64, fade: i64, holding: &Holding) {
        self.round = round;
        self.any = false;
        let sides = self.left.iter_mut().zip(self.right.iter_mut());
        for (i, (l, r)) in sides.enumerate() {
            (*l, *r) = stretch.input(round - fade + i as i64, fade, holding);
            self.any |= *l != 0.0 || *r != 0.0;
        }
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
    /// may bring back.
    before: [Before; 2],
    /// The audio for the first layer, until its beat.
    hand: Option<LayerAudio>,
    /// A chunk kept back, so that a layer can always be ended with a fade.
    spare: Option<SharedChunk>,
    /// The next stretch's number.
    number: u32,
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
    /// Nothing recorded, with fades of `fade` frames. Allocates.
    pub fn new(fade: usize) -> Capture {
        Capture {
            stretches: [None; STRETCHES],
            fresh: None,
            before: [Before::new(fade), Before::new(fade)],
            hand: None,
            spare: None,
            number: 0,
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

    /// Makes sure of the chunk kept back. // RT
    pub fn keep_spare(&mut self, port: &mut dyn Port) -> bool {
        if self.spare.is_none() {
            self.spare = port.chunk();
        }
        self.spare.is_some()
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
    pub fn end_first(&mut self, frames: i64, exact: f64, made: Made) {
        let fade = self.fade;
        let Some(stretch) = self.capture.stretches.first_mut() else {
            return;
        };
        let Some(stretch) = stretch.as_mut().filter(|s| s.first) else {
            return;
        };
        let was = stretch.frames.replace(frames);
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
        if was.is_some_and(|was| was - fade < fresh.at.min(frames)) {
            // The end is blended already, for the length before. It is only
            // just in: write it again.
            fresh.at = fresh.at.min(tail);
            return;
        }
        // The input there may be too old to be read again; the layer has it.
        let audio = &mut fresh.layer.audio;
        let [before, _] = &self.capture.before;
        for at in tail..frames.min(fresh.at) {
            let place = at.unsigned_abs();
            let (l, r) = before.blend(at - tail, fade, audio.read(place));
            audio.write(place, l, r);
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
            s.close = Some(close);
        }
        if let Some(fresh) = &mut self.capture.fresh {
            fresh.rewrite_from(close);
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
                let from = meta.from.max(w.now);
                self.recall_before(&stretch, meta.round, w.holding);
                self.capture.fresh = Some(Fresh {
                    layer,
                    meta: Meta { from, ..meta },
                    at,
                    written: at,
                });
            }
        }
        let past = |f: &Fresh| f.meta.stretch == stretch.number && f.at > close - f.meta.round;
        if self.capture.fresh.as_ref().is_some_and(past) {
            // In a short loop it may sound already.
            self.fade_out(Which::Fresh, w.now, w.scratch);
            if let Some(fresh) = &mut self.capture.fresh {
                fresh.meta.from = fresh.meta.from.max(w.now);
                fresh.rewrite_from(close);
            }
        }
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
    fn recall_before(&mut self, stretch: &Stretch, round: i64, holding: &Holding) {
        let [newest, _] = &self.capture.before;
        if newest.round != round {
            self.capture.before.swap(0, 1);
        }
        let [before, _] = &mut self.capture.before;
        if before.round != round {
            // More than one round back: the loop is short, so the holding
            // buffer still has it.
            before.fill(stretch, round, self.fade, holding);
        }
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
            if stretch.close.is_none_or(|close| round.start < close) {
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
        let from = self.repeats_from(&stretch, &round);
        let from = from.max(self.capture.whole).max(w.now);
        self.capture.before.swap(0, 1);
        let [before, _] = &mut self.capture.before;
        before.fill(&stretch, round.start, self.fade, w.holding);
        let meta = Meta {
            layer: self.number(),
            stretch: stretch.number,
            round: round.start,
            round_end: round.end(),
            frames,
            from,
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
        });
        Written::Whole
    }

    /// The run frame from which a layer recorded in `round` may sound,
    /// though its end is still coming in. // RT
    fn repeats_from(&self, stretch: &Stretch, round: &Round) -> i64 {
        let as_played = !stretch.turned
            && stretch.reversed == self.reverse
            && (self.rounds.half || !stretch.is_half());
        if as_played {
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
    pub fn time_fresh(&mut self, from: i64) {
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
        let repeats = self.repeats_from(&stretch, &round).max(from);
        if let Some(fresh) = &mut self.capture.fresh {
            fresh.meta.from = repeats;
        }
    }

    /// Writes the layer as far as its input is in. // RT
    fn write_layer(&mut self, until: i64, w: &mut Work, port: &mut dyn Port) -> Written {
        const CHUNK: i64 = CHUNK_FRAMES as i64;
        let fade = self.fade;
        let capture = &mut self.capture;
        let (Some(Some(stretch)), Some(fresh)) =
            (capture.stretches.first().copied(), &mut capture.fresh)
        else {
            return Written::UpToDate;
        };
        let [before, _] = &capture.before;
        let audio = &mut fresh.layer.audio;
        let frames = fresh.meta.frames;
        let known = !stretch.first || stretch.frames.is_some();
        let tail = if known { frames - fade } else { i64::MAX };
        // Where the fade after the end is over, and nothing more is played.
        let quiet = stretch.close.map(|c| c + fade - fresh.meta.round);
        loop {
            if let Some(quiet) = quiet.filter(|q| known && fresh.at >= *q.max(&fresh.written)) {
                if before.any {
                    fresh.at = fresh.at.max(tail);
                } else {
                    let end = quiet.min(frames);
                    audio.shorten(end.unsigned_abs());
                    capture.whole = fresh.meta.round + end + stretch.shift;
                    fresh.meta.frames = if stretch.first { frames } else { end };
                    return Written::Whole;
                }
            }
            if fresh.at >= frames {
                let end = quiet.map_or(frames, |quiet| quiet.min(frames));
                capture.whole = fresh.meta.round + end + stretch.shift;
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
                if index < audio.places() {
                    chunk = port.chunk();
                    if stretch.close.is_some() && chunk.is_none() {
                        chunk = capture.spare.take();
                    }
                }
                match chunk {
                    Some(chunk) => {
                        if let Err(chunk) = audio.give_at(index, chunk) {
                            // Not reached: the place is there and empty.
                            std::mem::forget(chunk);
                        }
                    }
                    None if stretch.close.is_some() => {}
                    None if stretch.first => return Written::Full(run),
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
                if at >= tail {
                    sound = before.blend(at - tail, fade, sound);
                }
                (*l, *r) = sound;
            }
            audio.write_run(fresh.at.unsigned_abs(), left, right);
            fresh.at += ready;
        }
    }

    /// The layer being recorded is whole: it joins the others, unless it is
    /// silent. // RT
    fn finish_layer(&mut self, w: &mut Work) {
        let Some(Fresh { layer, meta, .. }) = self.capture.fresh.take() else {
            return;
        };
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
        let played = settled - stretch.shift - fresh.meta.round;
        let mut limit = played.min(fresh.at).min(fresh.meta.frames - self.fade);
        if stretch.first {
            // The loop may still be cut to fewer bars or beats.
            if unit > 0.0 {
                let units = (played as f64 / unit).floor().max(1.0);
                limit = limit.min((units * unit) as i64);
            }
            limit = limit.min(played) - self.fade;
        }
        let layer = fresh.meta.layer;
        let audio = &fresh.layer.audio;
        fresh.meta.sending.send(audio, layer, limit, false, port)
    }
}

impl Fresh {
    /// Goes back to run frame `close`, if it is past it: from there on the
    /// layer is written again. // RT
    fn rewrite_from(&mut self, close: i64) {
        let at = (close - self.meta.round).max(0);
        if self.at > at {
            self.written = self.written.max(self.at);
            self.at = at;
            self.meta.loud = self.meta.loud.filter(|loud| *loud < at);
        }
    }
}
