//! To Track (looper design, "To track"): what a loop becomes on tracks of
//! the song, and the files for it.
//!
//! **Where.** One pass, on the beat nearest to the playhead; a free loop
//! exactly at the playhead. With the song's loop range on, the range is
//! filled and the last copy cut. The copies follow each other as the looper's
//! rounds do: each start is rounded on its own ([`round_start`]), so they do
//! not drift. A place in the song is a tick, which may be longer than a frame:
//! a copy begins on the first tick in its round, so many frames into the file,
//! and the copy before it goes on until there. So the file may hold the first
//! frames of the next round after its own.
//!
//! **What.** The loop engine itself plays the loop, and one round is written
//! after a round that is not: the join is the one that is heard when it goes
//! round. The layers are read as for a bounce.

use crate::bounce::media_words;
use crate::jobs::Work;
use crate::loops_out::read_for_loop;
use core_dsp::looper::{
    BlockFacts, Grid, LayerAudio, LoadedLayer, LoadedLoop, LoopEngine, LoopId, Out, Port,
    SharedChunk, Shifts, round_start,
};
use core_engine::schedule::TempoTable;
use core_host::builtin::looper::loop_level;
use core_media::MediaError;
use core_media::import::{Imported, MediaImporter, SourceInfo, import_reserved};
use core_model::command::NewMedia;
use core_model::command::looper::{LoopCopy, LoopTrack, LooperCmd};
use core_model::document::{Document, MediaItem, SlotOwner};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{PluginInstanceId, SeqId};
use core_model::looper::LoopRow;
use core_model::mixer::StripKind;
use core_model::sequence::Sequence;
use core_model::time::Tick;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// More copies than this are refused: each is a region of the song.
const MOST_COPIES: u64 = 10_000;
/// How many frames are rendered at once.
const BLOCK: usize = 4_096;
/// How many rounds are looked at for one of the longer ones.
const ROUNDS: u64 = 64;

/// A loop as the user knows it.
pub(crate) fn loop_name(id: LoopId) -> &'static str {
    match id {
        LoopId::One => "Loop 1",
        LoopId::Two => "Loop 2",
    }
}

/// What is to be made of a loop.
#[derive(Debug, Clone)]
pub struct Plan {
    pub(crate) slot: PluginInstanceId,
    pub(crate) id: LoopId,
    pub(crate) seq: SeqId,
    /// The loop, with the layers that are heard only.
    pub(crate) row: LoopRow,
    /// One track per layer.
    pub(crate) split: bool,
    /// The copies on each track; at least one.
    pub(crate) copies: Vec<LoopCopy>,
    /// Whether they fill the song's loop range.
    pub(crate) in_range: bool,
    /// Effects after the looper on its strip, which the new tracks do not play
    /// through.
    pub(crate) effects_not_copied: bool,
    /// The song's rate, at which the file is made.
    rate: u32,
    /// The round that is written, and how much from its start on.
    round: u64,
    frames: u64,
}

/// How many plain rounds one heard round takes.
fn width(row: &LoopRow) -> u64 {
    if row.half { 2 } else { 1 }
}

/// The loop's length in frames at `rate`, with Half off.
fn exact_at(row: &LoopRow, rate: u32) -> f64 {
    row.frames_exact * (f64::from(rate) / row.rate)
}

/// The beat of `s` that is nearest to `t`, but never before the song begins.
fn nearest_beat(s: &Sequence, t: Tick) -> Tick {
    let start = -s.start_offset.0;
    let e = s.meter.entry_at(t);
    let beat = e.meter.beat_ticks().max(1);
    let before = e.tick.0 + (t.0 - e.tick.0).div_euclid(beat) * beat;
    // A change of meter begins a beat too.
    let next = s.meter.entries().iter().map(|e| e.tick.0);
    let next = next.filter(|n| *n > t.0).min();
    let after = next.map_or(before + beat, |n| n.min(before + beat));
    let near = t.0 - before < after - t.0;
    Tick(if near && before >= start {
        before
    } else {
        after
    })
}

/// The first tick at or after frame `at`.
fn tick_from(table: &TempoTable, at: u64) -> Tick {
    let mut t = table.frame_to_tick(at);
    while table.tick_to_frame(t) < at {
        t = Tick(t.0 + 1);
    }
    t
}

/// What To Track makes of loop `id` of looper `slot`, with the playhead at
/// `at`, and `looped` when the song's loop is on. The sentence says why
/// nothing can be made. `row` is that loop in the song.
pub(crate) fn plan(
    doc: &Document,
    slot: PluginInstanceId,
    id: LoopId,
    split: bool,
    (seq, at): (SeqId, Tick),
    looped: bool,
) -> Result<Plan, String> {
    let held = doc.plugin_slot(slot);
    let row = held
        .and_then(|s| s.looper.as_deref())
        .and_then(|s| s.loops.get(usize::from(id == LoopId::Two)))
        .filter(|r| r.shown > 0 && !r.layers.is_empty());
    let Some(row) = row else {
        return Err(format!("{} is empty.", loop_name(id)));
    };
    let mut row = row.clone();
    row.layers.truncate(usize::from(row.shown));
    let s = doc.sequence(seq).map_err(|e| e.to_string())?;
    let rate = doc.settings().format.sample_rate;
    let table = TempoTable::build(&s.tempo, -s.start_offset, f64::from(rate));
    let start = Tick(-s.start_offset.0);
    let range = s.loop_range.filter(|_| looped);
    let from = match range {
        Some(r) => r.start.max(start),
        None if row.beats.is_some() => nearest_beat(s, at.max(start)),
        None => at.max(start),
    };
    let (width, exact) = (width(&row), exact_at(&row, rate));
    let round = |k: u64| round_start(k.saturating_mul(width), exact);
    if round(1) == 0 {
        return Err(format!("{} is empty.", loop_name(id)));
    }
    let first = table.tick_to_frame(from);
    let copies = match range {
        None => vec![LoopCopy {
            tick: from,
            source_offset: 0,
            length: round(1),
        }],
        Some(r) => {
            let room = table.tick_to_frame(r.end).saturating_sub(first);
            let count = (room as f64 / (exact * width as f64)).ceil() as u64;
            if count > MOST_COPIES {
                return Err(format!(
                    "The loop range has room for {count} copies of {}. Make it shorter.",
                    loop_name(id)
                ));
            }
            fill(&table, first, room, round)
        }
    };
    if copies.is_empty() {
        return Err("The loop range is too short.".into());
    }
    // Rounds differ by a frame when the length is not whole: a long one has
    // all that a short one has.
    let long = |k: &u64| round(k + 1) - round(*k);
    let mut best = 1;
    for k in 2..=ROUNDS {
        if long(&k) > long(&best) {
            best = k;
        }
    }
    let needed = copies.iter().map(|c| c.source_offset + c.length).max();
    Ok(Plan {
        slot,
        id,
        seq,
        split,
        copies,
        in_range: range.is_some(),
        effects_not_copied: effects_not_copied(doc, slot, id),
        rate,
        round: best,
        frames: long(&best).max(needed.unwrap_or(0)),
        row,
    })
}

/// Whether loop `id` of looper `slot` plays through effects after the looper
/// that new tracks do not: one with an output of its own skips them.
pub(crate) fn effects_not_copied(doc: &Document, slot: PluginInstanceId, id: LoopId) -> bool {
    let set = doc.plugin_slot(slot).and_then(|s| s.looper.as_deref());
    let row = set.and_then(|s| s.loops.get(usize::from(id == LoopId::Two)));
    if row.is_some_and(|r| r.output.is_some()) {
        return false;
    }
    let (strip, after) = match doc.find_slot(slot) {
        Some(SlotOwner::Insert(strip, i)) => (strip, i + 1),
        // The EQ comes before the inserts.
        Some(SlotOwner::Eq(strip)) => (strip, 0),
        _ => return false,
    };
    // What is on the master is heard on the new tracks too.
    doc.mixer().strip(strip).is_ok_and(|s| {
        s.kind != StripKind::Master && s.inserts.iter().skip(after).any(|p| !p.bypass)
    })
}

/// Copies from frame `first` on, over `room` frames; copy k is round k.
fn fill(table: &TempoTable, first: u64, room: u64, round: impl Fn(u64) -> u64) -> Vec<LoopCopy> {
    let end = first + room;
    let mut copies: Vec<LoopCopy> = Vec::new();
    let mut k = 0;
    // One frame more is only rounding.
    while round(k) == 0 && room > 0 || round(k) + 1 < room {
        let begins = first + round(k);
        let tick = tick_from(table, begins);
        let at = table.tick_to_frame(tick);
        if at >= end {
            break;
        }
        // The one before goes on until here.
        if let Some(last) = copies.last_mut() {
            last.length = at - table.tick_to_frame(last.tick);
        }
        copies.push(LoopCopy {
            tick,
            source_offset: at - begins,
            length: (first + round(k + 1)).min(end).saturating_sub(at).max(1),
        });
        k += 1;
    }
    copies
}

impl Plan {
    /// The names of the tracks, from the top.
    pub(crate) fn names(&self) -> Vec<String> {
        let name = loop_name(self.id);
        if !self.split {
            return vec![name.to_string()];
        }
        let n = self.row.layers.len();
        (1..=n).map(|i| format!("{name} layer {i}")).collect()
    }

    /// The command that puts `files`, one for each track, in the song.
    pub(crate) fn command(&self, files: &[Imported]) -> LooperCmd {
        let names = self.names().into_iter();
        let tracks = names.zip(files).map(|(name, f)| LoopTrack {
            name,
            media: NewMedia {
                path: f.path.clone(),
                sample_rate: f.sample_rate,
                channels: f.channels,
                length_frames: f.length_frames,
                content_hash: f.content_hash.clone(),
                name: f.name.clone(),
            },
            copies: self.copies.clone(),
        });
        LooperCmd::ToTrack {
            slot: self.slot,
            loop_: u8::from(self.id == LoopId::Two),
            seq: self.seq,
            tracks: tracks.collect(),
        }
    }
}

/// What the thread needs that makes the files.
pub(crate) struct Job {
    pub plan: Plan,
    /// The loop's layers in the song's media, in order.
    pub items: Vec<MediaItem>,
    /// The song's folder.
    pub root: PathBuf,
    /// The names no new file may have.
    pub reserved: BTreeSet<String>,
}

/// Makes the files. What a failure or a cancel leaves is removed.
pub(crate) fn run(job: Job, progress: &AtomicU32, cancel: &AtomicBool) -> Work {
    let mut files = Vec::new();
    let made = make(&job, &mut files, progress, cancel);
    let made = match made {
        // Cancelled after the last file.
        Ok(()) if cancel.load(Ordering::Relaxed) => Err(MediaError::Cancelled),
        made => made,
    };
    let Err(e) = made else {
        return Work::LoopToTrack {
            plan: Box::new(job.plan),
            files: Ok(files),
        };
    };
    for f in &files {
        let _ = std::fs::remove_file(job.root.join(&f.path));
    }
    match e {
        MediaError::Cancelled => Work::Cancelled,
        e => Work::LoopToTrack {
            plan: Box::new(job.plan),
            files: Err(media_words(&e)),
        },
    }
}

fn make(
    job: &Job,
    files: &mut Vec<Imported>,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<(), MediaError> {
    let plan = &job.plan;
    let all: Vec<usize> = (0..job.items.len()).collect();
    let per_track = if plan.split { 1 } else { all.len().max(1) };
    let names = plan.names();
    let n = names.len().max(1) as f32;
    let format = AudioFormat {
        sample_rate: plan.rate,
        // Loops may be louder than full scale.
        depth: BitDepth::Float32,
    };
    for (i, (name, layers)) in names.iter().zip(all.chunks(per_track)).enumerate() {
        let sound = Sound::read(job, layers, cancel)?;
        let done = import_reserved(
            &sound,
            // No file: the name is all it is used for.
            Path::new(name),
            &job.root,
            format,
            name,
            &job.reserved,
            &mut |f| progress.store(((i as f32 + f) / n).to_bits(), Ordering::Relaxed),
            cancel,
        )?;
        files.extend(done);
    }
    Ok(())
}

/// Some layers of a loop, as a source of audio.
struct Sound<'a> {
    plan: &'a Plan,
    /// The engine that plays them, before its first block. It alone holds
    /// their audio, which can be hundreds of megabytes; it plays once.
    engine: Mutex<Option<LoopEngine>>,
}

impl<'a> Sound<'a> {
    /// Reads the layers `which`. One that cannot be had, or not all of it,
    /// is an error that names it: no file is to have a hole.
    fn read(job: &'a Job, which: &[usize], cancel: &AtomicBool) -> Result<Sound<'a>, MediaError> {
        let plan = &job.plan;
        let mut layers = Vec::new();
        for i in which {
            if cancel.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled);
            }
            let (Some(l), Some(item)) = (plan.row.layers.get(*i), job.items.get(*i)) else {
                return Err(MediaError::Io("a layer of the loop is gone".into()));
            };
            let (pcm, problem) =
                read_for_loop(item, &job.root, &plan.row, l.speed, f64::from(plan.rate));
            if let Some(why) = problem {
                return Err(MediaError::Io(why));
            }
            layers.extend(pcm.map(|pcm| {
                Some(LoadedLayer {
                    audio: LayerAudio::from_samples(&pcm.left, &pcm.right),
                    speed: l.speed,
                    reversed: l.reversed,
                })
            }));
        }
        let engine = Mutex::new(Some(engine(plan, layers)?));
        Ok(Sound { plan, engine })
    }
}

/// The engine with these layers, before its first block.
fn engine(plan: &Plan, layers: Vec<Option<LoadedLayer>>) -> Result<LoopEngine, MediaError> {
    let (row, id) = (&plan.row, plan.id);
    let shown = u16::try_from(layers.len()).unwrap_or(u16::MAX);
    let mut engine = LoopEngine::new(f64::from(plan.rate));
    let loop_ = LoadedLoop {
        layers: layers.into(),
        len_beats: row.beats,
        frames_exact: exact_at(row, plan.rate),
        bpm: row.bpm,
        offset_beats: 0.0,
        on: false,
    };
    if engine.load(id, loop_).is_err() {
        return Err(MediaError::Io("the loop cannot be played".into()));
    }
    engine.set(id, row.reverse, row.half, loop_level(row.level_db), shown);
    Ok(engine)
}

/// Nothing is recorded, so nothing is asked for.
struct NoPort;

impl Port for NoPort {
    fn chunk(&mut self) -> Option<SharedChunk> {
        None
    }

    fn layer(&mut self) -> Option<LayerAudio> {
        None
    }

    fn send(&mut self, _: Out) -> Result<(), Out> {
        Ok(())
    }
}

impl MediaImporter for Sound<'_> {
    fn probe(&self, _: &Path) -> Result<SourceInfo, MediaError> {
        Ok(SourceInfo {
            format_name: "Loop".into(),
            sample_rate: f64::from(self.plan.rate),
            bits: 32,
            channels: 2,
            frames: self.plan.frames,
        })
    }

    /// The round of the plan, and what follows it, as the engine plays them
    /// after the round before.
    fn decode(
        &self,
        _: &Path,
        _: u32,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
        cancel: &AtomicBool,
    ) -> Result<u64, MediaError> {
        let row = &self.plan.row;
        let (width, exact) = (width(row), exact_at(row, self.plan.rate));
        let engine = self.engine.lock().unwrap_or_else(|e| e.into_inner()).take();
        let mut engine = engine.ok_or_else(|| MediaError::Io("the loop was played".into()))?;
        // The run frame 0 is where the loop's round 0 began.
        let mut run = round_start(self.plan.round.saturating_sub(1) * width, exact);
        let from = round_start(self.plan.round * width, exact);
        let to = from + self.plan.frames;
        engine.resume(self.plan.id, run);
        let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let mut out = Vec::with_capacity(2 * BLOCK);
        while run < to {
            if cancel.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled);
            }
            let until = if run < from { from } else { to };
            let n = usize::try_from(until - run).map_or(BLOCK, |n| n.min(BLOCK));
            let (l, r) = (
                left.get_mut(..n).unwrap_or_default(),
                right.get_mut(..n).unwrap_or_default(),
            );
            l.fill(0.0);
            r.fill(0.0);
            engine.process(l, r, &facts(run, self.plan), &mut NoPort);
            if run >= from {
                out.clear();
                out.extend(l.iter().zip(r.iter()).flat_map(|(l, r)| [*l, *r]));
                sink(&out)?;
            }
            run += n as u64;
        }
        Ok(self.plan.frames)
    }
}

/// A song that stands still.
fn facts(run: u64, plan: &Plan) -> BlockFacts {
    BlockFacts {
        run,
        playing: false,
        beats: 0.0,
        bar_start_beats: 0.0,
        grid: Grid {
            bpm: plan.row.bpm,
            sample_rate: f64::from(plan.rate),
            quarters_per_beat: 1.0,
            beats_per_bar: plan.row.beats_per_bar.max(1),
        },
        jumped: false,
        song_started: false,
        song_stopped: false,
        shift: Shifts::default(),
        arrival: 0,
    }
}
