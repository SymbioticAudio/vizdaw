//! What the panel shows of a looper ([`LooperRow`]) and the shapes of its
//! layers ([`Peaks`]).

use super::looper::{BOTH, index, of, set_of};
use super::{Inner, Session, host};
use crate::looper::{LooperInputRow, LooperLoopRow, LooperRow, LooperView};
use core_dsp::looper::{CHUNK_FRAMES, LoopId, SharedChunk};
use core_engine::input::MonitorRoute;
use core_model::document::Document;
use core_model::ids::{MediaId, PluginInstanceId, SeqId, StripId};
use core_model::lane::{Lane, LaneInput};
use core_model::looper::LoopSet;
use core_model::mixer::{Output, StripKind};
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The parts a layer's shape has.
pub const LAYER_PEAKS: usize = 72;
/// A layer's highest level, 0 to 1, in each of [`LAYER_PEAKS`] equal parts of
/// its loop.
pub type LayerPeaks = Arc<[f32; LAYER_PEAKS]>;

/// The shapes of the layers, in the order their files play. Each is worked
/// out once, on a thread, and stays until the song closes: an Undo may bring
/// its layer back.
#[derive(Default)]
pub(super) struct Peaks {
    /// Of layers that the song does not have yet, by token.
    new: BTreeMap<u32, Shape>,
    of: BTreeMap<MediaId, Shape>,
}

enum Shape {
    Coming(Receiver<LayerPeaks>),
    /// As it was recorded, and the other way round once that was asked for.
    Here(LayerPeaks, Option<LayerPeaks>),
}

impl Peaks {
    /// A layer has ended: `chunks` are its audio, `frames` its length, and
    /// `whole` that of all its loop.
    pub fn layer(&mut self, token: u32, chunks: Vec<(u32, SharedChunk)>, frames: u64, whole: u64) {
        let (to, from) = channel();
        let work = move || {
            let _ = to.send(Arc::new(of_chunks(&chunks, frames, whole)));
        };
        let thread = std::thread::Builder::new().name("vizdaw-loop-peaks".into());
        if thread.spawn(work).is_ok() {
            self.new.insert(token, Shape::Coming(from));
        }
    }

    /// The song took the layer as `media`, or did not take it.
    pub fn landed(&mut self, token: u32, media: Option<MediaId>) {
        if let (Some(shape), Some(m)) = (self.new.remove(&token), media) {
            self.of.insert(m, shape);
        }
    }

    /// The shape of a file that was read.
    pub fn read(&mut self, media: MediaId, peaks: LayerPeaks) {
        self.of.insert(media, Shape::Here(peaks, None));
    }

    /// `turned`: the other way round.
    fn get(&mut self, media: MediaId, turned: bool) -> Option<LayerPeaks> {
        let shape = self.of.get_mut(&media)?;
        if let Shape::Coming(from) = shape {
            match from.try_recv() {
                Ok(peaks) => *shape = Shape::Here(peaks, None),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.of.remove(&media);
                    return None;
                }
            }
        }
        match shape {
            Shape::Here(peaks, _) if !turned => Some(Arc::clone(peaks)),
            Shape::Here(peaks, back) => {
                let turn = || {
                    let mut all = **peaks;
                    all.reverse();
                    Arc::new(all)
                };
                Some(Arc::clone(back.get_or_insert_with(turn)))
            }
            Shape::Coming(_) => None,
        }
    }
}

/// How many frames a layer made at `speed` has in all of a loop of
/// `frames_exact` frames. One that ends before is silent from there on.
pub(super) fn whole_frames(frames_exact: f64, speed: f32) -> u64 {
    // The cast saturates, and takes NaN to 0.
    (frames_exact * f64::from(speed)).round() as u64
}

/// The part that frame `at` of `frames` is in.
fn part(at: u64, frames: u64) -> usize {
    let part = u128::from(at) * LAYER_PEAKS as u128 / u128::from(frames.max(1));
    usize::try_from(part).map_or(LAYER_PEAKS - 1, |p| p.min(LAYER_PEAKS - 1))
}

/// Raises the parts of `whole` frames by the samples of a stretch that begins
/// at frame `from`, up to frame `frames`.
fn raise(
    to: &mut [f32; LAYER_PEAKS],
    from: u64,
    [frames, whole]: [u64; 2],
    left: &[f32],
    right: &[f32],
) {
    for (at, (l, r)) in (from..frames).zip(left.iter().zip(right)) {
        if let Some(p) = to.get_mut(part(at, whole)) {
            *p = p.max(l.abs().max(r.abs()).min(1.0));
        }
    }
}

fn of_chunks(chunks: &[(u32, SharedChunk)], frames: u64, whole: u64) -> [f32; LAYER_PEAKS] {
    let ends = [frames, whole.max(frames)];
    let mut out = [0.0; LAYER_PEAKS];
    for (place, c) in chunks {
        let from = u64::from(*place) * CHUNK_FRAMES as u64;
        raise(&mut out, from, ends, &c.left, &c.right);
    }
    out
}

/// The shape of a whole file, whose loop is `whole` frames long.
pub(super) fn of_file(left: &[f32], right: &[f32], whole: u64) -> LayerPeaks {
    let mut out = [0.0; LAYER_PEAKS];
    let frames = left.len() as u64;
    raise(&mut out, 0, [frames, whole.max(frames)], left, right);
    Arc::new(out)
}

/// The strips whose sound comes through `strip`, itself included.
fn feeding(doc: &Document, strip: StripId) -> BTreeSet<StripId> {
    let mixer = doc.mixer();
    let mut out = BTreeSet::from([strip]);
    loop {
        let before = out.len();
        for s in mixer.strips().values() {
            let to = match s.output {
                Output::Master => mixer.master(),
                Output::Bus(b) => b,
            };
            let mut targets = s.sends.iter().map(|x| x.target).chain([to]);
            if targets.any(|t| out.contains(&t)) {
                out.insert(s.id);
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

/// Whether a track listens to an audio input.
fn is_live(l: &Lane) -> bool {
    matches!(l.input, Some(LaneInput::Audio { .. }))
}

impl Inner {
    /// Where the song is now: the sequence that is loaded, else the one
    /// shown.
    fn song_place(&self, id: u64) -> Option<(SeqId, Tick)> {
        host::position(id).or_else(|| {
            let seq = self.selected_seq()?;
            Some((seq, self.cursor.unwrap_or(Tick::ZERO)))
        })
    }

    /// The input a looper on strip `strip` listens to, whether it does not
    /// hear it now, and whether other sound is mixed in.
    fn looper_input(
        &self,
        id: u64,
        strip: StripId,
        seq: SeqId,
    ) -> (Option<LooperInputRow>, bool, bool) {
        let doc = self.doc();
        let Ok(s) = doc.sequence(seq) else {
            return (None, false, false);
        };
        let kinds: Vec<StripKind> = feeding(doc, strip)
            .iter()
            .filter_map(|x| doc.mixer().strip(*x).ok())
            .map(|x| x.kind)
            .collect();
        let feeds = |l: &&Lane| {
            let path = l.audio_out.map(StripKind::AudioPath);
            let dest = l.midi_dest.map(StripKind::Instrument);
            path.into_iter().chain(dest).any(|k| kinds.contains(&k))
        };
        let lanes: Vec<&Lane> = s.lanes.iter().filter(feeds).collect();
        let own_strip = lanes.iter().any(|l| is_live(l)) && lanes.iter().any(|l| !is_live(l));
        let own = doc.mixer().strip(strip).map(|x| x.kind);
        let Ok(StripKind::AudioPath(path)) = own else {
            return (None, false, own_strip);
        };
        let playing = host::transport_playing(id);
        let recording = self.recording.is_some();
        let hears = |l: &Lane| {
            let route = MonitorRoute {
                lane: l.id,
                path,
                left: 0,
                right: 0,
                mode: l.monitor,
                armed: l.arm,
            };
            route.heard(playing, recording)
        };
        let live = lanes.iter().filter(|l| is_live(l));
        // One that is heard, if any is.
        let input = live.clone().find(|l| hears(l)).or(live.clone().next());
        let row = input.map(|l| LooperInputRow {
            seq: seq.0,
            lane: l.id.0,
            monitoring: l.monitor.into(),
        });
        let deaf = input.is_some_and(|l| !hears(l));
        (row, deaf, own_strip)
    }
}

impl Session {
    /// Looper `slot` for its panel: what the song and the session know, what
    /// its engine does, and the shapes of each loop's layers that sound,
    /// oldest first, as they play forward. `None`: it is no looper.
    pub fn looper(&self, slot: u64) -> Option<(LooperRow, LooperView, [Vec<LayerPeaks>; 2])> {
        let now = self.looper_now(slot)?;
        let mut inner = self.lock_inner();
        let slot = PluginInstanceId(slot);
        let doc = inner.doc();
        set_of(doc, slot)?;
        let strip = doc.mixer().slots().find(|(_, p)| p.id == slot)?.0;
        let place = inner.song_place(self.id);
        let at = place.and_then(|(seq, tick)| Some((doc.sequence(seq).ok()?, tick)));
        let bpm = at.map_or(120.0, |(s, tick)| s.tempo.bpm_at(tick));
        let meter = at.map_or(4, |(s, tick)| s.meter.entry_at(tick).meter.num);
        let (input, not_hearing, own_strip) = place.map_or((None, false, false), |(seq, _)| {
            inner.looper_input(self.id, strip, seq)
        });
        let LoopSet {
            loops,
            take_turns,
            stop_at,
            with_song,
            ..
        } = now.set;
        let mut errors = now.file_error;
        let rows = BOTH.map(|id| {
            let [one, two] = &loops;
            let row = if id == LoopId::One { one } else { two };
            LooperLoopRow {
                unit: row.unit,
                count: row.count,
                beats_per_bar: if row.layers.is_empty() {
                    u16::from(meter)
                } else {
                    row.beats_per_bar
                },
                beats: row.beats,
                level_db: row.level_db,
                reverse: row.reverse,
                half: row.half,
                layers: u16::try_from(row.layers.len()).unwrap_or(u16::MAX),
                shown: row.shown,
                full: of(&now.full, id),
                missing: of(&now.missing, id),
                file_error: errors.get_mut(index(id)).and_then(Option::take),
            }
        });
        let all = &mut inner.loops.peaks;
        let peaks = loops.each_ref().map(|row| {
            let layers = row.layers.iter().take(usize::from(row.shown));
            layers
                .filter_map(|l| all.get(l.media, l.reversed))
                .collect()
        });
        let row = LooperRow {
            loops: rows,
            take_turns,
            stop_at,
            with_song,
            bpm,
            sample_rate: host::device(self.id).map_or(0.0, |d| d.1),
            input,
            not_hearing,
            own_strip,
        };
        Some((row, now.view, peaks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_dsp::looper::Chunk;

    #[test]
    fn a_shape_is_the_same_from_chunks_and_from_the_file() {
        // A loud frame in part 10, one at the very end, and a silent chunk
        // that never came.
        let frames = 3 * CHUNK_FRAMES as u64 - 7;
        let mut left = vec![0.0; frames as usize];
        let loud = frames as usize * 10 / LAYER_PEAKS + 1;
        left[loud] = -0.5;
        left[frames as usize - 1] = 3.0;
        let mut chunks = Vec::new();
        for (i, part) in left.chunks(CHUNK_FRAMES).enumerate() {
            if part.iter().all(|x| *x == 0.0) {
                continue;
            }
            let mut c = Chunk::silent();
            Arc::get_mut(&mut c).unwrap().left[..part.len()].copy_from_slice(part);
            chunks.push((i as u32, c));
        }
        let right = vec![0.0; left.len()];
        let shape = of_chunks(&chunks, frames, frames);
        assert_eq!(shape, *of_file(&left, &right, frames));
        assert_eq!((shape[10], shape[LAYER_PEAKS - 1]), (0.5, 1.0));
        assert_eq!(shape.iter().filter(|p| **p > 0.0).count(), 2);
        // It ends in the middle of its loop, and is silent from there on.
        let shape = of_chunks(&chunks, frames, 2 * frames);
        assert_eq!(shape, *of_file(&left, &right, 2 * frames));
        assert_eq!((shape[5], shape[LAYER_PEAKS / 2 - 1]), (0.5, 1.0));
        assert_eq!(shape.iter().filter(|p| **p > 0.0).count(), 2);
    }
}
