//! One loop: its layers, its place in time, and the changes that can be
//! made to it. How it records is in `capture`, how it sounds in `playback`.

use super::capture::{Capture, Fresh};
use super::clock::LengthSpec;
use super::memory::{Holding, LayerAudio};
use super::outbox::{Finished, News, Outbox, Sending};
use super::place::{FAR, LONG_AGO, Rounds};
use super::playback::{Ending, Enter, Level, PIECE, Scratch, Tail, Voice, Which};
use super::port::{LayerFacts, LoadedLayer, LoadedLoop, MAX_LAYERS, Port};
use super::rules::LoopId;

/// The parts of the engine that a loop works with at one moment.
pub(super) struct Work<'a> {
    /// The input of the last 2 seconds.
    pub holding: &'a Holding,
    pub out: &'a mut Outbox,
    pub scratch: &'a mut Scratch,
    /// The run frame that sounds next.
    pub now: i64,
}

/// What a loop's first layer settled.
#[derive(Debug, Clone, Copy)]
pub(super) struct Made {
    pub spec: LengthSpec,
    /// The length with Half off, in half beats: an odd number of beats made
    /// with Half on leaves one. None for a free loop.
    pub half_beats: Option<u32>,
    /// The frames in one beat with Half off; 0 for a free loop.
    pub beat: f64,
    pub bpm: f64,
    pub beats_per_bar: u16,
    /// The distance from the looper's origin, in quarter notes.
    pub offset_beats: f64,
}

impl Made {
    const NOTHING: Made = Made {
        spec: LengthSpec {
            unit: super::clock::Unit::Bars,
            count: 0,
        },
        half_beats: None,
        beat: 0.0,
        bpm: 0.0,
        beats_per_bar: 4,
        offset_beats: 0.0,
    };

    /// The length in whole beats with Half off. // RT
    pub fn beats(&self) -> Option<u32> {
        self.half_beats.filter(|b| b % 2 == 0).map(|b| b / 2)
    }
}

/// What the engine knows of a layer besides its audio.
#[derive(Debug, Clone, Copy)]
pub(super) struct Meta {
    /// Its number for the host.
    pub layer: u32,
    /// The stretch of recording it came from.
    pub stretch: u32,
    /// The first run frame of the round it was played in.
    pub round: i64,
    /// The first run frame of the round after.
    pub round_end: i64,
    /// Its length.
    pub frames: i64,
    /// The run frame at which it starts to sound, and how.
    pub from: i64,
    pub enter: Enter,
    /// The peak of what was played just before its round, if known.
    pub lead: Option<f32>,
    /// Whether its end is blended by a long join.
    pub long: bool,
    /// Its first frame above the silence limit.
    pub loud: Option<i64>,
    /// The run frame at which it is handed to the host. Until then a late
    /// press may still change it.
    pub due: i64,
    /// Whether the host has been told that it is finished.
    pub announced: bool,
    pub sending: Sending,
    pub facts: LayerFacts,
}

impl Meta {
    /// The layer was faded out at run frame `now`, or not there, and comes
    /// back. // RT
    pub fn come_back(&mut self, now: i64, fade: i64) {
        if self.from < now + fade {
            self.from = self.from.max(now);
            self.enter = Enter::Soft;
        }
    }
}

/// One of the two loops.
pub(super) struct Tape {
    id: LoopId,
    /// The length of a fade, in frames.
    pub fade: i64,
    /// The length of a long join, in frames.
    pub long: i64,
    /// How long a layer stays open to a press that comes late, in frames.
    settle: i64,
    /// How long after a round's start an overdub's end still means that
    /// start, in frames.
    late_foot: i64,
    pub made: Made,
    pub rounds: Rounds,
    pub reverse: bool,
    pub half: bool,
    /// The layers from the front, undone ones included.
    pub layers: Box<[Option<LoadedLayer>]>,
    /// One for each place in `layers` and more.
    pub metas: Box<[Meta]>,
    pub count: usize,
    /// How many layers sound.
    pub shown: usize,
    pub voice: Option<Voice>,
    /// The run frame from which the loop played, if it does.
    pub began: i64,
    /// The run frame at which its first layer ended.
    pub first_end: i64,
    /// A small shift to make at a run frame, a round's start.
    pub later: Option<(i64, i64)>,
    pub level: Level,
    /// Shut while the loop's way out is changed: 1 or 0, or on the way.
    pub gate: Level,
    /// It opens with the next block.
    pub opens: bool,
    pub tail: Tail,
    pub capture: Capture,
    /// The frames in one bar or beat of the first layer, which may be cut to
    /// fewer of them; 0 for a free loop.
    pub unit: f64,
    /// The next layer's number.
    next_layer: u32,
}

impl Tape {
    /// An empty loop, with these times in frames. Allocates.
    pub fn new(id: LoopId, fade: i64, long: i64, settle: i64, late_foot: i64) -> Tape {
        let none = Meta {
            layer: 0,
            stretch: 0,
            round: 0,
            round_end: 0,
            frames: 0,
            from: LONG_AGO,
            enter: Enter::Soft,
            lead: None,
            long: false,
            loud: None,
            due: 0,
            announced: true,
            sending: Sending::default(),
            facts: Made::NOTHING.facts(false, 1.0, false, 0.0),
        };
        let size = usize::try_from(fade).unwrap_or(1);
        Tape {
            id,
            fade,
            long,
            settle,
            late_foot,
            made: Made::NOTHING,
            rounds: Rounds::none(),
            reverse: false,
            half: false,
            layers: std::iter::repeat_with(|| None).take(MAX_LAYERS).collect(),
            metas: vec![none; MAX_LAYERS].into_boxed_slice(),
            count: 0,
            shown: 0,
            voice: None,
            began: 0,
            first_end: LONG_AGO,
            later: None,
            level: Level::ONE,
            gate: Level::ONE,
            opens: false,
            tail: Tail::new(size),
            capture: Capture::new(size, usize::try_from(long).unwrap_or(1)),
            unit: 0.0,
            // Loop 1 has the even numbers, loop 2 the odd ones.
            next_layer: u32::from(id == LoopId::Two),
        }
    }

    /// A number for a new layer. // RT
    pub fn number(&mut self) -> u32 {
        let layer = self.next_layer;
        self.next_layer = layer.wrapping_add(2);
        layer
    }

    /// Starts the loop at run frame `from`, now or later. // RT
    pub fn start(&mut self, from: i64, w: &mut Work) {
        if !self.sounds() {
            self.level.land();
        }
        self.voice = Some(Voice {
            from,
            soft: false,
            ending: Ending::Never,
        });
        self.began = from;
        self.enter_all(from, w);
    }

    /// Has every layer come in at run frame `from`, each in its way. // RT
    fn enter_all(&mut self, from: i64, w: &mut Work) {
        for i in 0..self.count {
            let layer = self.layers.get(i).and_then(Option::as_ref);
            let Some((layer, meta)) = layer.zip(self.metas.get(i)) else {
                continue;
            };
            let enter = self.enter(layer, meta, (from, w.now), w.scratch);
            if let Some(meta) = self.metas.get_mut(i) {
                meta.from = from;
                meta.enter = enter;
            }
        }
        self.time_fresh(from, w);
    }

    /// Stops the sound, with a fade. // RT
    pub fn stop(&mut self, w: &mut Work) {
        self.fade_out(Which::All, w.now, w.scratch);
        self.voice = None;
        self.later = None;
    }

    /// Takes back an ending: the sound comes up again. // RT
    pub fn play_on(&mut self, w: &mut Work) {
        let Some(Voice { ending, .. }) = self.voice else {
            // It had ended before the press came in.
            self.start(w.now, w);
            return;
        };
        if matches!(ending, Ending::Fade(..)) {
            self.fade_out(Which::All, w.now, w.scratch);
            self.voice = Some(Voice {
                from: w.now,
                soft: true,
                ending: Ending::Never,
            });
        } else if let Some(voice) = &mut self.voice {
            voice.ending = Ending::Never;
        }
    }

    /// Plays from other rounds, or in the other direction, from now on. An
    /// overdub goes on in the new way as another layer. // RT
    pub fn turn(&mut self, rounds: Rounds, reverse: bool, w: &mut Work) {
        self.fade_out(Which::All, w.now, w.scratch);
        self.rounds = rounds;
        self.reverse = reverse;
        self.later = None;
        let waits = self.voice.map(|v| v.from).filter(|from| *from > w.now);
        if let Some(voice) = &mut self.voice {
            // One that waits for its beat waits on.
            voice.from = voice.from.max(w.now);
            voice.soft = waits.is_none();
            if matches!(voice.ending, Ending::At(_)) {
                let end = rounds.round_at(w.now).end() - self.fade;
                voice.ending = Ending::At(end.max(w.now));
            }
        }
        // A layer whose end is still coming in sounds again when it is in.
        let ready = w.now + self.capture.shift() + self.fade;
        for meta in self.metas.iter_mut().take(self.count) {
            meta.from = meta.from.min(w.now);
            meta.enter = Enter::Soft;
        }
        if let Some(Fresh { meta, .. }) = &mut self.capture.fresh {
            meta.from = ready;
            meta.enter = Enter::Soft;
        }
        self.reopen(w);
        if let Some(from) = waits {
            self.enter_all(from, w);
        }
    }

    /// Shows the first `shown` layers; the first always shows. // RT
    pub fn show(&mut self, shown: usize, w: &mut Work) {
        let shown = shown.min(self.count).max(self.count.min(1));
        for i in shown..self.shown {
            self.fade_out(Which::One(i), w.now, w.scratch);
        }
        let shown_again = self.metas.iter_mut().take(shown).skip(self.shown);
        for meta in shown_again {
            meta.come_back(w.now, self.fade);
        }
        self.shown = shown;
    }

    /// Puts a finished layer on top of those shown. The undone ones go.
    /// // RT
    pub fn add_layer(&mut self, layer: LoadedLayer, meta: Meta, w: &mut Work) {
        self.let_go(self.shown, w);
        let place = self.layers.get_mut(self.count).filter(|p| p.is_none());
        if let (Some(place), Some(to)) = (place, self.metas.get_mut(self.count)) {
            *place = Some(layer);
            *to = Meta {
                // The layer may be whole only at the end of this piece.
                due: w.now + self.settle + PIECE as i64,
                ..meta
            };
            self.count += 1;
            self.shown = self.count;
        } else {
            // Layers were shown again meanwhile, and it has no place. The
            // host gets it all the same.
            w.out.put(self.news(&meta), layer.audio);
        }
    }

    /// Lets the layers from the `from`th on go, in order. // RT
    fn let_go(&mut self, from: usize, w: &mut Work) {
        for i in from..self.count {
            let news = self.metas.get(i).map_or(News::None, |m| self.news(m));
            if let Some(layer) = self.layers.get_mut(i).and_then(Option::take) {
                w.out.put(news, layer.audio);
            }
        }
        self.count = self.count.min(from);
    }

    /// What is known of the newest layer. // RT
    pub fn newest(&self) -> Option<Meta> {
        let last = self.count.checked_sub(1)?;
        self.metas.get(last).copied()
    }

    /// Takes the newest layer off the list. // RT
    pub fn lift_newest(&mut self, w: &mut Work) -> Option<(LoadedLayer, Meta)> {
        let meta = self.newest()?;
        let last = self.count - 1;
        if last < self.shown {
            self.fade_out(Which::One(last), w.now, w.scratch);
        }
        self.count = last;
        self.shown = self.shown.min(last);
        let layer = self.layers.get_mut(last)?.take()?;
        Some((layer, meta))
    }

    /// What the host must still hear of a finished layer that goes. // RT
    fn news(&self, meta: &Meta) -> News {
        if meta.announced {
            News::None
        } else {
            News::Finished(self.finished(meta))
        }
    }

    /// A finished layer, for the host. // RT
    fn finished(&self, meta: &Meta) -> Finished {
        Finished {
            layer: meta.layer,
            id: self.id,
            frames: meta.frames,
            facts: meta.facts,
            sending: meta.sending,
        }
    }

    /// The earliest run frame at which the recording may still be ended: the
    /// host has got what came before. // RT
    pub fn open_since(&self, now: i64) -> i64 {
        now - self.settle - self.capture.newest_shift()
    }

    /// The run frame that is meant by the end of the overdub at `close`: a
    /// foot that comes down just after a round began meant the end of the
    /// one before. // RT
    pub fn meant_close(&self, close: i64) -> i64 {
        let Some(open) = self.capture.newest().filter(|s| !s.first) else {
            return close;
        };
        let round = open.round_start(close);
        if open.open < round && close - round <= self.late_foot {
            round
        } else {
            close
        }
    }

    /// Sends the host what has settled. False if it would not take all of
    /// it. // RT
    pub fn send(&mut self, now: i64, port: &mut dyn Port) -> bool {
        self.send_listed(|meta| meta.due <= now, port) && self.send_fresh(now - self.settle, port)
    }

    /// Whether the host has still to hear of a finished layer in the list, or
    /// of one that is still being written though it was `ended`. // RT
    pub fn unannounced(&self, ended: bool) -> bool {
        let mut listed = self.metas.iter().take(self.count);
        listed.any(|meta| !meta.announced) || self.capture.writes_ended(ended)
    }

    /// Sends the finished layers made before layer number `layer`, so that
    /// the host hears of them in order. False if it would not take all of
    /// them. // RT
    pub fn send_before(&mut self, layer: u32, port: &mut dyn Port) -> bool {
        self.send_listed(|meta| meta.layer < layer, port)
    }

    /// Sends the layers from the front that are `ready`. // RT
    fn send_listed(&mut self, ready: impl Fn(&Meta) -> bool, port: &mut dyn Port) -> bool {
        for i in 0..self.count {
            let Some(meta) = self.metas.get(i).copied() else {
                break;
            };
            if meta.announced {
                continue;
            }
            if !ready(&meta) {
                break;
            }
            let mut finished = self.finished(&meta);
            let layer = self.layers.get(i).and_then(Option::as_ref);
            let sent = layer.is_none_or(|l| finished.send(&l.audio, port));
            if let Some(meta) = self.metas.get_mut(i) {
                meta.sending = finished.sending;
                meta.announced = sent;
            }
            if !sent {
                return false;
            }
        }
        true
    }

    /// Removes everything. Layers the host has not been told of are still
    /// handed to it; one being recorded is dropped. // RT
    pub fn erase(&mut self, w: &mut Work) {
        self.stop(w);
        self.drop_capture(w);
        self.let_go(0, w);
        self.shown = 0;
        self.rounds = Rounds::none();
        self.made = Made::NOTHING;
    }

    /// Takes a loop from the song in place of this one, whose layers come
    /// back, except those the host has not been told of: they go to it as
    /// news. A loop that cannot be played comes straight back in `Err`.
    /// // RT
    pub fn load(&mut self, new: LoadedLoop, w: &mut Work) -> Result<LoadedLoop, LoadedLoop> {
        let full = new.layers.iter().any(Option::is_some);
        let range = (2 * self.fade) as f64..=FAR as f64;
        if new.layers.len() > MAX_LAYERS || (full && !range.contains(&new.frames_exact)) {
            return Err(new);
        }
        self.fade_out(Which::All, w.now, w.scratch);
        self.drop_capture(w);
        for i in 0..self.count {
            let news = self.metas.get(i).map_or(News::None, |m| self.news(m));
            if let News::None = news {
                continue;
            }
            if let Some(layer) = self.layers.get_mut(i).and_then(Option::take) {
                w.out.put(news, layer.audio);
            }
        }
        let old = LoadedLoop {
            layers: std::mem::replace(&mut self.layers, new.layers),
            len_beats: self.made.beats(),
            frames_exact: self.rounds.exact,
            bpm: self.made.bpm,
            offset_beats: self.made.offset_beats,
            on: false,
        };
        let filled = self.layers.iter().rposition(Option::is_some);
        self.count = filled.map_or(0, |last| last + 1);
        self.shown = self.count;
        for layer in self.layers.iter_mut().flatten() {
            layer.speed = if layer.speed.is_finite() && layer.speed > 0.0 {
                layer.speed.clamp(0.5, 2.0)
            } else {
                1.0
            };
        }
        for meta in &mut self.metas {
            meta.announced = true;
            meta.from = LONG_AGO;
            meta.enter = Enter::Soft;
            meta.lead = None;
        }
        self.later = None;
        if !full {
            self.voice = None;
            self.rounds = Rounds::none();
            self.made = Made::NOTHING;
            return Ok(old);
        }
        let waits = self.voice.map(|v| v.from).filter(|from| *from > w.now);
        if let Some(voice) = &mut self.voice {
            voice.from = voice.from.max(w.now);
            voice.soft = waits.is_none();
        }
        if self.rounds.exact != new.frames_exact {
            self.rounds = Rounds {
                start: self.rounds.round_at(w.now).start,
                exact: new.frames_exact,
                base: 0,
                half: self.half,
            };
        }
        let beats = new.len_beats.filter(|b| *b > 0);
        let or_none = |v: f64| if v.abs() <= 1e6 { v } else { 0.0 };
        self.made = Made {
            half_beats: beats.map(|b| b.saturating_mul(2)),
            beat: beats.map_or(0.0, |b| new.frames_exact / f64::from(b)),
            bpm: or_none(new.bpm),
            offset_beats: or_none(new.offset_beats),
            ..Made::NOTHING
        };
        if let Some(from) = waits {
            self.enter_all(from, w);
        }
        Ok(old)
    }

    /// How the loop's layers of this speed and direction are described.
    /// // RT
    pub fn facts(&self, first: bool, speed: f32, reversed: bool) -> LayerFacts {
        self.made.facts(first, speed, reversed, self.rounds.exact)
    }
}

impl Made {
    /// The facts of a layer of a loop `frames_exact` long. // RT
    fn facts(&self, first: bool, speed: f32, reversed: bool, frames_exact: f64) -> LayerFacts {
        LayerFacts {
            first,
            spec: self.spec,
            beats: self.beats(),
            frames_exact,
            bpm: self.bpm,
            speed,
            reversed,
            offset_beats: self.offset_beats,
            beats_per_bar: self.beats_per_bar,
        }
    }
}

/// Lets go of a layer that will not be finished. // RT
pub(super) fn give_up(audio: LayerAudio, meta: &Meta, out: &mut Outbox) {
    out.put(News::dropped(meta.layer, meta.sending), audio);
}
