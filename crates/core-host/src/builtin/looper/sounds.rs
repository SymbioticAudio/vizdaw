//! The audio of a slot's layers at the rates it is played at, and what the
//! store knows of the engine's loops.

use super::resample::{convert, layer_frames};
use core_dsp::looper::{
    CHUNK_FRAMES, Chunk, LayerAudio, LayerPcm, LoadedLayer, LoopId, MAX_LAYERS, SharedChunk,
};
use core_model::ids::MediaId;
use core_model::looper::{LoopLayer, LoopRow};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A loop's layers as the engine takes them.
pub(super) type Layers = Box<[Option<LoadedLayer>]>;

/// A layer's audio in chunks, shared with the engine.
#[derive(Clone, Default)]
pub(super) struct Held {
    pub chunks: Vec<Option<SharedChunk>>,
    pub frames: u64,
}

/// The audio of a layer's file, in chunks. Those that are silent are left
/// out.
#[derive(Clone)]
pub struct LayerSound {
    audio: Held,
    rate: f64,
}

impl LayerSound {
    /// Takes in a file that was read. Not for the audio thread.
    pub fn new(pcm: &LayerPcm) -> LayerSound {
        LayerSound {
            audio: Held::new(pcm),
            rate: pcm.rate,
        }
    }
}

/// A layer's audio as it was captured or came with the song, and at the rate
/// it was last played at. It is always converted from the first.
pub(super) struct Sound {
    first: Cut,
    now: Option<Cut>,
}

/// A layer's audio, ready to be played.
#[derive(Clone)]
struct Cut {
    audio: Held,
    rate: f64,
    /// The frames that the engine reads of it, which come of its loop's
    /// length and its speed. It may hold fewer.
    frames: usize,
}

impl Sound {
    /// A layer as the engine made it, which reads `frames` of it.
    pub fn captured(audio: Held, rate: f64, frames: usize) -> Sound {
        Sound {
            first: Cut {
                audio,
                rate,
                frames,
            },
            now: None,
        }
    }

    /// Layer `l` of `row`, from its file. One that ends before its loop does
    /// is silent from there on.
    pub fn file(file: LayerSound, row: &LoopRow, l: &LoopLayer) -> Sound {
        let LayerSound { audio, rate } = file;
        let long = usize::try_from(audio.frames).unwrap_or(usize::MAX);
        let frames = frames_of(row, l, rate).max(long);
        Sound::captured(audio, rate, frames)
    }

    /// The audio at `rate` for an engine that reads `frames` of it, if it is
    /// there.
    fn at(&self, rate: f64, frames: usize) -> Option<&Held> {
        let mut cuts = [&self.first].into_iter().chain(&self.now);
        let cut = cuts.find(|c| c.rate == rate && is_as_long(c.frames, frames));
        cut.map(|c| &c.audio)
    }

    /// How many chunks it holds.
    pub fn chunks(&self) -> usize {
        let count = |c: &Cut| c.audio.chunks.iter().flatten().count();
        count(&self.first) + self.now.as_ref().map_or(0, count)
    }

    /// Takes in what was made of it.
    fn put(&mut self, cut: Cut) {
        self.now = Some(cut);
    }
}

/// Whether two lengths are the same but for rounding.
fn is_as_long(a: usize, b: usize) -> bool {
    a.abs_diff(b) <= 1
}

/// The frames that the engine reads of layer `l` of `row` at `rate`.
fn frames_of(row: &LoopRow, l: &LoopLayer, rate: f64) -> usize {
    layer_frames(row.frames_exact * (rate / row.rate), l.speed)
}

/// A layer to be made ready at another rate.
pub(super) struct Job {
    id: LoopId,
    name: Name,
    first: Cut,
    /// The length of its loop, and the rate that is counted at.
    frames_exact: f64,
    loop_rate: f64,
    speed: f32,
    /// The rate wanted, and the frames.
    pub rate: f64,
    frames: usize,
}

impl Job {
    /// The loop it is for.
    pub fn loop_(&self) -> LoopId {
        self.id
    }

    /// The layer at the rate wanted. `go_on` is asked every few
    /// milliseconds; None once it says no.
    pub fn run(&self, go_on: &mut dyn FnMut() -> bool) -> Option<Held> {
        let pcm = self.first.audio.pcm(self.first.rate);
        let (exact, rate) = (self.frames_exact, self.loop_rate);
        let pcm = convert(&pcm, exact, rate, self.speed, self.rate, go_on)?;
        go_on().then(|| Held::new(&pcm))
    }
}

/// What the song calls a layer of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Name {
    /// Nothing yet: it is just finished.
    Unlanded(u32),
    /// This.
    Media(MediaId),
    /// Nothing: the song did not take it.
    Refused,
}

/// A layer the engine has. Its audio is in [`Side::sounds`].
#[derive(Clone, Copy)]
pub(super) struct Known {
    pub name: Name,
    pub speed: f32,
    pub reversed: bool,
    /// How many frames the engine reads of it.
    pub frames: usize,
    /// It is silent in the engine: its audio could not be had, or the loop
    /// is not ready yet.
    pub missing: bool,
}

/// What the store knows of one of the engine's loops.
#[derive(Default)]
pub(super) struct Side {
    /// Its layers from the front, undone ones included.
    pub known: Vec<Known>,
    /// How many of them sound.
    pub shown: u16,
    /// The audio of the layers that the engine or the song has. One that the
    /// engine let go of stays until the song does too.
    pub sounds: BTreeMap<Name, Sound>,
    /// How many finished layers came from the engine.
    pub told: u32,
    /// What the loop will be when the message on its way is carried out.
    pub coming: Option<(Vec<Known>, u16)>,
    /// The loop may not be as the song has it.
    pub unsettled: bool,
    /// The song changed after that message was sent.
    pub newer: bool,
}

impl Held {
    /// The audio in new chunks, but for the silent ones.
    fn new(pcm: &LayerPcm) -> Held {
        let sides = (pcm.left.chunks(CHUNK_FRAMES)).zip(pcm.right.chunks(CHUNK_FRAMES));
        let chunk = |(l, r): (&[f32], &[f32])| {
            let silent = l.iter().chain(r).all(|s| *s == 0.0);
            let part = (!silent).then(|| LayerAudio::from_samples(l, r))?;
            part.chunk(0).cloned()
        };
        Held {
            chunks: sides.map(chunk).collect(),
            frames: pcm.left.len().min(pcm.right.len()) as u64,
        }
    }

    /// Puts a chunk in its place.
    pub fn put(&mut self, index: usize, chunk: SharedChunk) {
        if self.chunks.len() <= index {
            self.chunks.resize(index + 1, None);
        }
        if let Some(place) = self.chunks.get_mut(index) {
            *place = Some(chunk);
        }
    }

    /// A layer of the same chunks. Only the last is copied: a layer's length
    /// is what was written to it.
    fn layer(&self) -> LayerAudio {
        let frames = usize::try_from(self.frames).unwrap_or(0);
        let mut layer = LayerAudio::with_capacity(frames.div_ceil(CHUNK_FRAMES));
        let Some(last) = frames.checked_sub(1).map(|f| f / CHUNK_FRAMES) else {
            return layer;
        };
        for (i, chunk) in self.chunks.iter().enumerate().take(last) {
            if let Some(chunk) = chunk {
                let _ = layer.give_at(i, Arc::clone(chunk));
            }
        }
        let _ = layer.give_at(last, Chunk::silent());
        let from = (last * CHUNK_FRAMES) as u64;
        let len = frames - last * CHUNK_FRAMES;
        match self.chunks.get(last).and_then(Option::as_ref) {
            Some(chunk) => {
                let sides = (chunk.left.get(..len), chunk.right.get(..len));
                let (l, r) = (sides.0.unwrap_or_default(), sides.1.unwrap_or_default());
                layer.write_run(from, l, r);
            }
            None => {
                layer.write(self.frames - 1, 0.0, 0.0);
            }
        }
        layer
    }

    /// All of it, one sample after another.
    fn pcm(&self, rate: f64) -> LayerPcm {
        let frames = usize::try_from(self.frames).unwrap_or(0);
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        let sides = left
            .chunks_mut(CHUNK_FRAMES)
            .zip(right.chunks_mut(CHUNK_FRAMES));
        for ((l, r), chunk) in sides.zip(&self.chunks) {
            if let Some(chunk) = chunk {
                l.iter_mut().zip(&chunk.left).for_each(|(to, s)| *to = *s);
                r.iter_mut().zip(&chunk.right).for_each(|(to, s)| *to = *s);
            }
        }
        LayerPcm { left, right, rate }
    }
}

impl Side {
    /// Whether the engine's layers at `rate` are, from the front, those of
    /// `row`, and as long.
    pub fn is(&self, row: &LoopRow, rate: f64) -> bool {
        let same = |(k, l): (&Known, &LoopLayer)| {
            k.name == Name::Media(l.media)
                && k.speed == l.speed
                && k.reversed == l.reversed
                && is_as_long(k.frames, frames_of(row, l, rate))
        };
        row.layers.is_empty() == self.known.is_empty()
            && row.layers.len() <= self.known.len()
            && self.known.iter().zip(&row.layers).all(same)
    }

    /// Lets go of the audio that neither the engine nor `row` has, and that
    /// is not on its way to the one or the other.
    pub fn prune(&mut self, row: &LoopRow) {
        let coming = self.coming.iter().flat_map(|(known, _)| known);
        let known: Vec<Name> = self.known.iter().chain(coming).map(|k| k.name).collect();
        self.sounds.retain(|name, _| {
            matches!(name, Name::Unlanded(_))
                || known.contains(name)
                || row.layers.iter().any(|l| Name::Media(l.media) == *name)
        });
    }

    /// Whether a layer of the engine's is silent though its audio is there.
    pub fn is_silent(&self) -> bool {
        let mut known = self.known.iter();
        known.any(|k| k.missing && self.sounds.contains_key(&k.name))
    }

    /// The first layer of `row` that is not ready at `rate`, and its audio.
    fn unready<'a>(&'a self, row: &'a LoopRow, rate: f64) -> Option<(&'a LoopLayer, &'a Sound)> {
        row.layers.iter().find_map(|l| {
            let sound = self.sounds.get(&Name::Media(l.media))?;
            let ready = sound.at(rate, frames_of(row, l, rate));
            ready.is_none().then_some((l, sound))
        })
    }

    /// Whether `row` cannot sound at `rate` yet.
    pub fn waits(&self, row: &LoopRow, rate: f64) -> bool {
        self.unready(row, rate).is_some()
    }

    /// Whether `row` is the loop that the engine plays now, with other
    /// layers on its first.
    pub fn is_edit(&self, row: &LoopRow) -> bool {
        match (self.known.first(), row.layers.front()) {
            (Some(k), Some(l)) => k.name == Name::Media(l.media) && !k.missing,
            _ => false,
        }
    }

    /// What is to be done next so that `row` can sound at `rate`.
    pub fn job(&self, id: LoopId, row: &LoopRow, rate: f64) -> Option<Job> {
        let (layer, sound) = self.unready(row, rate)?;
        Some(Job {
            id,
            name: Name::Media(layer.media),
            first: sound.first.clone(),
            frames_exact: row.frames_exact,
            loop_rate: row.rate,
            speed: layer.speed,
            rate,
            frames: frames_of(row, layer, rate),
        })
    }

    /// Whether `job`, one of this loop's, is still to be done.
    pub fn wants(&self, job: &Job) -> bool {
        let sound = self.sounds.get(&job.name);
        sound.is_some_and(|s| s.at(job.rate, job.frames).is_none())
    }

    /// Takes in what came of `job`.
    pub fn done(&mut self, job: &Job, audio: Held) {
        if let Some(sound) = self.sounds.get_mut(&job.name) {
            sound.put(Cut {
                audio,
                rate: job.rate,
                frames: job.frames,
            });
        }
    }

    /// The layers of `row` for the engine, all silent if one is not ready at
    /// `rate`, and how they are known.
    pub fn build(&self, row: &LoopRow, rate: f64) -> (Layers, Vec<Known>) {
        let waits = self.waits(row, rate);
        let named = row.layers.iter().map(|l| Known {
            name: Name::Media(l.media),
            speed: l.speed,
            reversed: l.reversed,
            frames: frames_of(row, l, rate),
            missing: waits,
        });
        self.fill(named.collect(), rate)
    }

    /// The same for the layers the engine has, in a loop of `frames_exact`
    /// frames at `rate`.
    pub fn rebuild(&self, rate: f64, frames_exact: f64) -> (Layers, Vec<Known>) {
        let mut known = self.known.clone();
        for k in &mut known {
            k.frames = layer_frames(frames_exact, k.speed);
        }
        let waits = known.iter().any(|k| {
            let sound = self.sounds.get(&k.name);
            sound.is_some_and(|s| s.at(rate, k.frames).is_none())
        });
        known.iter_mut().for_each(|k| k.missing = waits);
        self.fill(known, rate)
    }

    /// Finds the audio of all in `known` that are not to be silent.
    fn fill(&self, mut known: Vec<Known>, rate: f64) -> (Layers, Vec<Known>) {
        let mut layers: Layers = std::iter::repeat_with(|| None).take(MAX_LAYERS).collect();
        for (place, k) in layers.iter_mut().zip(&mut known) {
            let sound = self.sounds.get(&k.name).filter(|_| !k.missing);
            let audio = sound.and_then(|s| s.at(rate, k.frames));
            k.missing = audio.is_none();
            *place = Some(LoadedLayer {
                audio: audio.map_or_else(|| LayerAudio::with_capacity(0), Held::layer),
                speed: k.speed,
                reversed: k.reversed,
            });
        }
        (layers, known)
    }
}
