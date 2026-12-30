//! The audio of a slot's layers at the rates it is played at, and what the
//! store knows of the engine's loops.

use super::resample::convert;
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

/// A layer's audio as it was captured or came with the song, and at the rate
/// it was last played at. It is always converted from the first.
pub(super) struct Sound {
    first: First,
    /// The rate, and the audio.
    now: Option<(f64, Held)>,
}

/// A layer's audio as it was first had.
#[derive(Clone)]
enum First {
    /// In chunks, with its rate.
    Chunks(Held, f64),
    /// The song's.
    File(Arc<LayerPcm>),
}

impl Sound {
    /// A layer as the engine made it.
    pub fn captured(audio: Held, rate: f64) -> Sound {
        Sound {
            first: First::Chunks(audio, rate),
            now: None,
        }
    }

    /// A layer from its file.
    pub fn file(pcm: Arc<LayerPcm>) -> Sound {
        Sound {
            first: First::File(pcm),
            now: None,
        }
    }

    /// The audio at `rate`, if it is there.
    pub fn at(&self, rate: f64) -> Option<&Held> {
        match (&self.first, &self.now) {
            (First::Chunks(audio, own), _) if *own == rate => Some(audio),
            (_, Some((now, audio))) if *now == rate => Some(audio),
            _ => None,
        }
    }

    /// Takes in the audio at `rate`.
    fn put(&mut self, audio: Held, rate: f64) {
        if matches!(&self.first, First::File(pcm) if pcm.rate == rate) {
            // The file is not needed any more.
            self.first = First::Chunks(audio, rate);
            self.now = None;
        } else {
            self.now = Some((rate, audio));
        }
    }
}

/// A layer to be made ready at another rate.
pub(super) struct Job {
    id: LoopId,
    name: Name,
    first: First,
    /// The length of its loop, and the rate that is counted at.
    frames_exact: f64,
    loop_rate: f64,
    speed: f32,
    /// The rate wanted.
    pub rate: f64,
}

impl Job {
    /// The loop it is for.
    pub fn loop_(&self) -> LoopId {
        self.id
    }

    /// The layer at the rate wanted. `go_on` is asked every few
    /// milliseconds; None once it says no.
    pub fn run(&self, go_on: &mut dyn FnMut() -> bool) -> Option<Held> {
        let from_chunks;
        let pcm = match &self.first {
            First::Chunks(audio, own) => {
                from_chunks = audio.pcm(*own);
                &from_chunks
            }
            First::File(pcm) => &**pcm,
        };
        let (exact, rate) = (self.frames_exact, self.loop_rate);
        let pcm = convert(pcm, exact, rate, self.speed, self.rate, go_on)?;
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
    /// The audio in new chunks.
    fn new(pcm: &LayerPcm) -> Held {
        Held::of(&LayerAudio::from_samples(&pcm.left, &pcm.right))
    }

    fn of(audio: &LayerAudio) -> Held {
        Held {
            chunks: (0..audio.places())
                .map(|i| audio.chunk(i).cloned())
                .collect(),
            frames: audio.frames(),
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
    /// Whether the engine's layers are, from the front, those of `row`.
    pub fn is(&self, row: &LoopRow) -> bool {
        let same = |(k, l): (&Known, &LoopLayer)| {
            k.name == Name::Media(l.media) && k.speed == l.speed && k.reversed == l.reversed
        };
        row.layers.is_empty() == self.known.is_empty()
            && row.layers.len() <= self.known.len()
            && self.known.iter().zip(&row.layers).all(same)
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
            sound.at(rate).is_none().then_some((l, sound))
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
        })
    }

    /// Whether `job`, one of this loop's, is still to be done.
    pub fn wants(&self, job: &Job) -> bool {
        let sound = self.sounds.get(&job.name);
        sound.is_some_and(|s| s.at(job.rate).is_none())
    }

    /// Takes in what came of `job`.
    pub fn done(&mut self, job: &Job, audio: Held) {
        if let Some(sound) = self.sounds.get_mut(&job.name) {
            sound.put(audio, job.rate);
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
            missing: waits,
        });
        self.fill(named.collect(), rate)
    }

    /// The same for the layers the engine has.
    pub fn rebuild(&self, rate: f64) -> (Layers, Vec<Known>) {
        let mut sounds = self.known.iter().filter_map(|k| self.sounds.get(&k.name));
        let waits = sounds.any(|s| s.at(rate).is_none());
        let mut known = self.known.clone();
        known.iter_mut().for_each(|k| k.missing = waits);
        self.fill(known, rate)
    }

    /// Finds the audio of all in `known` that are not to be silent.
    fn fill(&self, mut known: Vec<Known>, rate: f64) -> (Layers, Vec<Known>) {
        let mut layers: Layers = std::iter::repeat_with(|| None).take(MAX_LAYERS).collect();
        for (place, k) in layers.iter_mut().zip(&mut known) {
            let sound = self.sounds.get(&k.name).filter(|_| !k.missing);
            let audio = sound.and_then(|s| s.at(rate));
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
