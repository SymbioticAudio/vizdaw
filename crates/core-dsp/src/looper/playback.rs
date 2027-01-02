//! What a loop sounds like: its layers read in place, faded wherever the
//! sound would otherwise jump.
//!
//! There is one way to change what plays: write the next 5 ms of the old
//! sound, fading out, into the loop's [`Tail`], make the change, and fade
//! the new sound in over it. The old sound needs nothing after that, so its
//! layers may go at once, and changes may come as close as they like.

use super::memory::LayerAudio;
use super::place::{Reading, Round, fall, hermite, rise};
use super::port::LoadedLayer;
use super::tape::{Meta, Tape};

/// The most frames worked on at once.
pub(super) const PIECE: usize = 256;
/// Room for the layer frames read for one piece: at double speed, with the
/// neighbours a read between frames needs.
const SOURCE: usize = 2 * PIECE + 16;

/// How a loop's sound will end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    /// It will not.
    Never,
    /// It is to be stopped at this run frame.
    At(i64),
    /// It fades from the first run frame to the second.
    Fade(i64, i64),
}

/// A loop that sounds, or is about to.
#[derive(Debug, Clone, Copy)]
pub(super) struct Voice {
    /// The run frame at which it starts.
    pub from: i64,
    /// Whether all of it fades in there, over another sound of the same
    /// loop. If not, each layer has its own way: [`Enter`].
    pub soft: bool,
    pub ending: Ending,
}

/// How a layer comes in, so that there is no step and no hit is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Enter {
    /// It fades in from its start on.
    Soft,
    /// At full level at once: it begins with a hit, which hides the edge.
    Full,
    /// Known early enough: it fades in before its start, from the layer's
    /// frames before it, and is at full level there.
    Ahead,
    /// The same for its first repeat. Its end is still coming in, so what
    /// fades in is the input from before its round.
    First,
}

impl Enter {
    /// The gain at run frame `at` of a layer that starts at `from`. // RT
    fn gain(self, at: i64, from: i64, fade: i64) -> f32 {
        match self {
            Enter::Soft => rise(at - from, fade),
            Enter::Full => rise(at - from, 0),
            Enter::Ahead | Enter::First => rise(at - from + fade, fade),
        }
    }

    /// The first run frame at which such a layer is heard. // RT
    fn heard(self, from: i64, fade: i64) -> i64 {
        match self {
            Enter::Soft | Enter::Full => from,
            Enter::Ahead | Enter::First => from - fade,
        }
    }
}

/// A layer begins with a hit if the 5 ms before are at least this much, 18
/// dB, below the peak of the 5 ms after.
const HIT: f32 = 0.125_892_54;

impl Voice {
    /// Its gain at run frame `at`. // RT
    fn gain(&self, at: i64, fade: i64) -> f32 {
        let ending = match self.ending {
            Ending::Fade(from, to) => fall(at - from, to - from),
            _ => 1.0,
        };
        if self.soft {
            rise(at - self.from, fade) * ending
        } else {
            ending
        }
    }
}

/// The end of what sounded before the last change, already faded.
pub(super) struct Tail {
    left: Box<[f32]>,
    right: Box<[f32]>,
    /// The place of the next frame to sound.
    next: usize,
    /// How many frames are left.
    len: usize,
}

impl Tail {
    /// An empty tail of up to `fade` frames. Allocates.
    pub fn new(fade: usize) -> Tail {
        Tail {
            left: vec![0.0; fade].into_boxed_slice(),
            right: vec![0.0; fade].into_boxed_slice(),
            next: 0,
            len: 0,
        }
    }

    /// Adds sound from the `at`th frame to come. // RT
    fn add(&mut self, at: usize, l: &[f32], r: &[f32]) {
        let size = self.left.len().max(1);
        for (i, (l, r)) in l.iter().zip(r).enumerate() {
            let place = (self.next + at + i) % size;
            if let (Some(to_l), Some(to_r)) = (self.left.get_mut(place), self.right.get_mut(place))
            {
                *to_l += *l;
                *to_r += *r;
            }
        }
        self.len = self.len.max((at + l.len()).min(size));
    }

    /// Adds the next frames to `l` and `r`, and lets them go. // RT
    fn play(&mut self, l: &mut [f32], r: &mut [f32]) {
        let size = self.left.len().max(1);
        let n = self.len.min(l.len());
        for (l, r) in l.iter_mut().zip(r).take(n) {
            if let (Some(from_l), Some(from_r)) =
                (self.left.get_mut(self.next), self.right.get_mut(self.next))
            {
                *l += std::mem::take(from_l);
                *r += std::mem::take(from_r);
            }
            self.next = (self.next + 1) % size;
        }
        self.len -= n;
    }

    /// Lets the next `frames` go unheard. // RT
    pub fn skip(&mut self, frames: i64) {
        let n = usize::try_from(frames).map_or(self.len, |f| f.min(self.len));
        for _ in 0..n {
            self.play(&mut [0.0], &mut [0.0]);
        }
    }
}

/// A loop's level, moved in a straight line over one fade.
#[derive(Debug, Clone, Copy)]
pub(super) struct Level {
    now: f32,
    target: f32,
    step: f32,
    left: i64,
}

impl Level {
    /// The largest level, +20 dB.
    const MOST: f32 = 10.0;

    /// Unity.
    pub const ONE: Level = Level {
        now: 1.0,
        target: 1.0,
        step: 0.0,
        left: 0,
    };

    /// Moves to `level` over `fade` frames, at once if that is 0. // RT
    pub fn go_to(&mut self, level: f32, fade: i64) {
        if !level.is_finite() {
            return;
        }
        let level = level.clamp(0.0, Level::MOST);
        if level != self.target {
            self.target = level;
            self.left = fade;
            self.step = (level - self.now) / fade.max(1) as f32;
        }
        if fade == 0 {
            self.land();
        }
    }

    /// Ends the move: nothing is heard of it. // RT
    pub fn land(&mut self) {
        self.now = self.target;
        self.left = 0;
    }

    /// Whether it is 0 or on the way there. // RT
    pub fn is_closing(&self) -> bool {
        self.target == 0.0
    }

    /// Whether it is 0 and stays there. // RT
    pub fn is_shut(&self) -> bool {
        self.left == 0 && self.now == 0.0
    }

    /// Lets the next `frames` go unheard. // RT
    pub fn skip(&mut self, frames: i64) {
        if frames >= self.left {
            self.land();
        } else {
            self.left -= frames;
            self.now += self.step * frames as f32;
        }
    }

    /// The gain of the next frame. // RT
    fn following(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.now += self.step;
            if self.left == 0 {
                self.now = self.target;
            }
        }
        self.now
    }
}

/// Buffers for one piece.
pub(super) struct Scratch {
    pub left: [f32; PIECE],
    pub right: [f32; PIECE],
    read: ReadScratch,
}

/// Buffers for reading one layer.
pub(super) struct ReadScratch {
    pub left: [f32; PIECE],
    pub right: [f32; PIECE],
    source_left: [f32; SOURCE],
    source_right: [f32; SOURCE],
    /// The voice's gain.
    gain: [f32; PIECE],
    /// The voice's gain with that of a layer that comes in.
    coming: [f32; PIECE],
}

impl Scratch {
    /// Allocates.
    pub fn new() -> Box<Scratch> {
        Box::new(Scratch {
            left: [0.0; PIECE],
            right: [0.0; PIECE],
            read: ReadScratch {
                left: [0.0; PIECE],
                right: [0.0; PIECE],
                source_left: [0.0; SOURCE],
                source_right: [0.0; SOURCE],
                gain: [0.0; PIECE],
                coming: [0.0; PIECE],
            },
        })
    }
}

/// Which of a loop's layers to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    /// All that are shown, and the one being recorded.
    All,
    /// Only this one of the list.
    One(usize),
    /// Only the one being recorded.
    Fresh,
}

/// Reads frames `k` and on of a round into the front of the scratch,
/// `n` of them.
///
/// A start reads 10 ms of every layer to tell a hit from a held sound, so
/// this must be cheap: up to the round's tail, layers read frame by frame, or
/// at half or double speed, have loops of their own. They give what the rule
/// after them gives. // RT
fn read_layer(audio: &LayerAudio, how: &Reading, k: i64, n: usize, to: &mut ReadScratch) {
    let even = how.even(k, n);
    let (left, left_rest) = to.left.split_at_mut(even.min(PIECE));
    let (right, right_rest) = to.right.split_at_mut(even.min(PIECE));
    let mut source = Source {
        audio,
        frames: how.frames,
        left: &mut to.source_left,
        right: &mut to.source_right,
    };
    if even > 0 {
        if how.step == 1.0 {
            let first = if how.backward {
                how.frames - k - even as i64
            } else {
                k
            };
            audio.read_run(first.max(0).unsigned_abs(), left, right);
        } else if how.step == 2.0 {
            let first = if how.backward {
                how.frames - 1 - 2 * (k + even as i64 - 1)
            } else {
                2 * k
            };
            source.fill(first, 2 * even);
            for (out, from) in [(&mut *left, &source.left), (&mut *right, &source.right)] {
                for (to, s) in out.iter_mut().zip(from.iter().step_by(2)) {
                    *to = *s;
                }
            }
        } else {
            // The lowest place read, in half frames.
            let first = if how.backward {
                2 * (how.frames - 1) - (k + even as i64 - 1)
            } else {
                k
            };
            let whole = first.div_euclid(2);
            source.fill(whole - 1, even / 2 + 4);
            let odd = first.rem_euclid(2) == 1;
            halves(source.left, odd, left);
            halves(source.right, odd, right);
        }
        if how.backward {
            left.reverse();
            right.reverse();
        }
    }
    let n = n - even;
    if n == 0 {
        return;
    }
    let k = k + even as i64;
    let (a, b) = (how.place(k), how.place(k + n as i64 - 1));
    let (first, last) = (floor(a.min(b)) - 1, floor(a.max(b)) + 2);
    source.fill(first, usize::try_from(last - first + 1).unwrap_or(SOURCE));
    let out = left_rest.iter_mut().zip(right_rest).take(n);
    for (i, (l, r)) in out.enumerate() {
        let place = how.place(k + i as i64);
        let whole = floor(place);
        let from = usize::try_from(whole - 1 - first).unwrap_or(0);
        let t = (place - whole as f64) as f32;
        let four = |s: &[f32]| match s.get(from..from + 4) {
            Some(&[a, b, c, d]) => hermite([a, b, c, d], t),
            _ => 0.0,
        };
        *l = four(source.left);
        *r = four(source.right);
    }
}

/// `place` rounded down. Some systems have no instruction for `f64::floor`,
/// and call a function for it. // RT
fn floor(place: f64) -> i64 {
    let whole = place as i64;
    whole - i64::from(place < whole as f64)
}

/// The frames of a layer, whose ends meet, and room to read them into.
struct Source<'a> {
    audio: &'a LayerAudio,
    /// The layer's length.
    frames: i64,
    left: &'a mut [f32; SOURCE],
    right: &'a mut [f32; SOURCE],
}

impl Source<'_> {
    /// Reads `count` frames from `first` on, which may lie before the layer
    /// or after it. // RT
    fn fill(&mut self, first: i64, count: usize) {
        let count = count.min(SOURCE);
        let mut done = 0;
        while done < count {
            let at = (first + done as i64).rem_euclid(self.frames);
            let run = usize::try_from(self.frames - at).map_or(count, |r| r.min(count - done));
            if let (Some(l), Some(r)) = (
                self.left.get_mut(done..done + run),
                self.right.get_mut(done..done + run),
            ) {
                self.audio.read_run(at.unsigned_abs(), l, r);
            }
            done += run;
        }
    }
}

/// Reads `source` at every half frame from its second frame on, or from the
/// middle after that if `odd`. // RT
fn halves(source: &[f32], odd: bool, out: &mut [f32]) {
    let between = |s: &[f32]| match *s {
        [a, b, c, d] => hermite([a, b, c, d], 0.5),
        _ => 0.0,
    };
    let (alone, pairs) = out.split_at_mut(usize::from(odd).min(out.len()));
    for (to, s) in alone.iter_mut().zip(source.windows(4)) {
        *to = between(s);
    }
    let source = source.get(usize::from(odd)..).unwrap_or_default();
    let (pairs, last) = pairs.split_at_mut(pairs.len() / 2 * 2);
    for (to, s) in pairs.chunks_exact_mut(2).zip(source.windows(4)) {
        if let ([on, off], [_, b, _, _]) = (to, s) {
            *on = *b;
            *off = between(s);
        }
    }
    if let (Some(to), Some(s)) = (last.first_mut(), source.get(pairs.len() / 2 + 1)) {
        *to = *s;
    }
}

impl Tape {
    /// Adds what the loop's voice sounds like from run frame `at` on to `l`
    /// and `r`, up to [`PIECE`] frames, without its level. // RT
    fn mix(&self, at: i64, which: Which, l: &mut [f32], r: &mut [f32], read: &mut ReadScratch) {
        let Some(voice) = self.voice else {
            return;
        };
        let n = l.len().min(r.len()).min(PIECE);
        let mut done = 0;
        while done < n {
            let t = at + done as i64;
            let round = self.rounds.round_at(t);
            let piece = usize::try_from(round.end() - t).map_or(1, |p| p.clamp(1, n - done));
            let heard = if voice.soft { 0 } else { self.fade };
            if t + piece as i64 > voice.from - heard {
                let l = l.get_mut(done..done + piece).unwrap_or_default();
                let r = r.get_mut(done..done + piece).unwrap_or_default();
                self.mix_in_round(&voice, &round, t, which, (l, r), read);
            }
            done += piece;
        }
    }

    /// [`Tape::mix`] within one round. // RT
    fn mix_in_round(
        &self,
        voice: &Voice,
        round: &Round,
        t: i64,
        which: Which,
        (l, r): (&mut [f32], &mut [f32]),
        read: &mut ReadScratch,
    ) {
        for (i, gain) in read.gain.iter_mut().take(l.len()).enumerate() {
            *gain = voice.gain(t + i as i64, self.fade);
        }
        let listed = self.layers.iter().zip(&self.metas);
        let listed = listed.map(|(layer, meta)| (layer.as_ref(), meta));
        let listed = listed.take(self.shown).enumerate();
        let listed = listed.filter(|(i, _)| which == Which::All || which == Which::One(*i));
        let fresh = self.capture.fresh.as_ref();
        let fresh = fresh.filter(|_| matches!(which, Which::All | Which::Fresh));
        let fresh = fresh.map(|f| (Some(&f.layer), &f.meta));
        // Which layers `read.coming` is for: most come in together.
        let mut coming = None;
        for (layer, meta) in listed.map(|(_, l)| l).chain(fresh) {
            let Some(layer) = layer else {
                continue;
            };
            let (from, enter) = (meta.from, meta.enter);
            if t + l.len() as i64 <= enter.heard(from, self.fade) {
                continue;
            }
            let backward = layer.reversed != self.reverse;
            let speed = f64::from(layer.speed);
            let how = Reading::new(&self.rounds, round.len, speed, backward, self.fade);
            if enter == Enter::First && t < from {
                // It starts with a round, so this ends before that.
                let first = t - from + self.fade;
                self.capture.read_before(meta, first, l.len(), read);
            } else {
                read_layer(&layer.audio, &how, t - round.start, l.len(), read);
            }
            // A layer that was there when the voice came up does so with it.
            let own = !(voice.soft && from <= voice.from);
            let own = own && enter.gain(t, from, self.fade) != 1.0;
            if own && coming != Some((enter, from)) {
                coming = Some((enter, from));
                let gains = read.coming.iter_mut().zip(&read.gain).take(l.len());
                for (i, (to, gain)) in gains.enumerate() {
                    *to = *gain * enter.gain(t + i as i64, from, self.fade);
                }
            }
            let gains = if own { &read.coming } else { &read.gain };
            let sound = read.left.iter().zip(&read.right).zip(gains);
            for ((l, r), ((a, b), gain)) in l.iter_mut().zip(r.iter_mut()).zip(sound) {
                *l += a * gain;
                *r += b * gain;
            }
        }
    }

    /// The loudest of the 5 ms of `layer` from run frame `at` on. // RT
    fn peak(&self, layer: &LoadedLayer, at: i64, read: &mut ReadScratch) -> f32 {
        let mut most = 0.0f32;
        let mut done = 0;
        while done < self.fade {
            let t = at + done;
            let round = self.rounds.round_at(t);
            let left = (round.end() - t).min(self.fade - done).max(1);
            let n = usize::try_from(left).map_or(PIECE, |n| n.min(PIECE));
            let backward = layer.reversed != self.reverse;
            let speed = f64::from(layer.speed);
            let how = Reading::new(&self.rounds, round.len, speed, backward, self.fade);
            read_layer(&layer.audio, &how, t - round.start, n, read);
            let both = read.left.iter().take(n).chain(read.right.iter().take(n));
            most = both.fold(most, |most, s| most.max(s.abs()));
            done += n as i64;
        }
        most
    }

    /// How `layer`, all there, comes in at run frame `from`, seen from
    /// `now`. // RT
    pub fn enter(
        &self,
        layer: &LoadedLayer,
        meta: &Meta,
        (from, now): (i64, i64),
        scratch: &mut Scratch,
    ) -> Enter {
        if from - now >= self.fade {
            return Enter::Ahead;
        }
        let read = &mut scratch.read;
        let from_top = self.rounds.round_at(from).start == from;
        let before = match meta.lead {
            // What was played before it says more than the layer's end,
            // which has the loop's last sound in it.
            Some(lead) if from_top && layer.reversed == self.reverse => lead,
            _ => self.peak(layer, from - self.fade, read),
        };
        if before <= self.peak(layer, from, read) * HIT {
            Enter::Full
        } else {
            Enter::Soft
        }
    }

    /// Fades out what plays from run frame `now`: writes it into the tail.
    /// The caller then changes it. // RT
    pub fn fade_out(&mut self, which: Which, now: i64, scratch: &mut Scratch) {
        if self.voice.is_none() {
            return;
        }
        let mut done = 0;
        while done < self.fade {
            let n = usize::try_from(self.fade - done).map_or(PIECE, |n| n.min(PIECE));
            let l = scratch.left.get_mut(..n).unwrap_or_default();
            let r = scratch.right.get_mut(..n).unwrap_or_default();
            l.iter_mut().chain(r.iter_mut()).for_each(|s| *s = 0.0);
            self.mix(now + done, which, l, r, &mut scratch.read);
            for (i, (l, r)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
                let gain = fall(done + i as i64, self.fade);
                *l *= gain;
                *r *= gain;
            }
            self.tail.add(done as usize, l, r);
            done += n as i64;
        }
    }

    /// Whether anything of the loop may sound. // RT
    pub fn sounds(&self) -> bool {
        self.voice.is_some() || self.tail.len > 0
    }

    /// Adds the loop to `l` and `r`, whose first frame is run frame `at`:
    /// up to [`PIECE`] frames. // RT
    pub fn render(&mut self, at: i64, l: &mut [f32], r: &mut [f32], scratch: &mut Scratch) {
        if !self.sounds() {
            self.gate.skip(l.len() as i64);
            return;
        }
        let n = l.len().min(PIECE);
        let own_l = scratch.left.get_mut(..n).unwrap_or_default();
        let own_r = scratch.right.get_mut(..n).unwrap_or_default();
        let both = own_l.iter_mut().chain(own_r.iter_mut());
        both.for_each(|s| *s = 0.0);
        self.mix(at, Which::All, own_l, own_r, &mut scratch.read);
        self.tail.play(own_l, own_r);
        let own = own_l.iter().zip(own_r.iter());
        for ((l, r), (a, b)) in l.iter_mut().zip(r).zip(own) {
            // An open gate is exactly 1, and changes no bit.
            let level = self.level.following() * self.gate.following();
            for (to, own) in [(l, a), (r, b)] {
                let sum = *to + own * level;
                if sum.is_finite() {
                    *to = sum;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looper::place::Rounds;

    /// What frame `k` of a round is, by the rule alone.
    fn by_the_rule(l: &[f32], how: &Reading, k: i64) -> f32 {
        let place = how.place(k);
        let at = |i: i64| l[(place.floor() as i64 + i).rem_euclid(how.frames) as usize];
        hermite(
            [at(-1), at(0), at(1), at(2)],
            (place - place.floor()) as f32,
        )
    }

    #[test]
    fn a_layer_is_read_by_the_rule_however_it_is_read() {
        let mut x = 1u32;
        let mut noise = |n: usize| -> Vec<f32> {
            let mut next = || {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 8) as f32 / 8_388_608.0 - 1.0
            };
            (0..n).map(|_| next()).collect()
        };
        let fade = 40;
        let mut scratch = Scratch::new();
        let mut ways = 0;
        for exact in [600.0, 601.0, 600.4, 599.6, 777.5] {
            for (half, speed) in [(false, 1.0), (true, 1.0), (false, 2.0), (true, 2.0)] {
                let rounds = Rounds {
                    start: 0,
                    exact,
                    base: 0,
                    half,
                };
                let frames = (exact * speed).round() as usize;
                let (l, r) = (noise(frames), noise(frames));
                let audio = LayerAudio::from_samples(&l, &r);
                for round in (0..3).scan(0, |at, _| {
                    let round = rounds.round_at(*at);
                    *at = round.end();
                    Some(round)
                }) {
                    for backward in [false, true] {
                        let how = Reading::new(&rounds, round.len, speed, backward, fade);
                        for (k, n) in
                            (0..round.len).flat_map(|k| [(k, 1), (k, 64), (k, 7), (k, 256)])
                        {
                            let n = n.min(round.len - k);
                            read_layer(&audio, &how, k, n as usize, &mut scratch.read);
                            for i in 0..n {
                                let got = [
                                    scratch.read.left[i as usize],
                                    scratch.read.right[i as usize],
                                ];
                                let want = [&l, &r].map(|s| by_the_rule(s, &how, k + i));
                                assert_eq!(got, want, "{how:?} {k} {n} {i}");
                            }
                            ways += 1;
                        }
                    }
                }
            }
        }
        assert!(ways > 100_000, "{ways}");
    }
}
