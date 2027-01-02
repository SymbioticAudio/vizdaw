//! The files of a Bounce in Place: every pass is rendered from the song's
//! start, and what sounded on each channel is written to a file of its own.
//!
//! **What is in a file.** It begins where its part does, and ends where the
//! last of its tail is gone, or at the limit. It lands as a region, whose
//! edges ramp: where the song has room before a sound that is there at once,
//! the file begins earlier by the ramp, and where the limit leaves room
//! it ends later by it. A region begins on a tick, so the file's first frame
//! is one that a tick has.
//!
//! **What fails it.** A plug-in or a file that the song has and the render
//! did not get: the song would lose it when the part is muted.

use super::{Gone, InPlacePlan, Missing, Pass, hear, listed, look};
use crate::bounce::{
    BLOCK, Copies, Lacks, Owned, Progress, Rendered, Song, loaded, media_words, render_song,
};
use crate::jobs::Work;
use crate::media::OfflineReasonRow;
use core_engine::bounce::{BounceSpec, StemPoint, TAIL_THRESHOLD, window};
use core_engine::schedule::{EDGE_FADE_SECONDS, PlayOnly, TempoTable};
use core_media::MediaError;
use core_media::caf::CafReader;
use core_media::import::{Imported, MediaImporter, SourceInfo, import_reserved};
use core_media::stream::MediaFile;
use core_model::command::bounce::bounced_names;
use core_model::document::Document;
use core_model::error::ModelError;
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{MediaId, PluginInstanceId, StripId};
use core_model::query::bounced::taken;
use core_model::query::{flatten, seq_length};
use core_model::selection::ViewFilter;
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

/// How often it looks whether new plug-in copies are there.
const POLL: Duration = Duration::from_millis(5);

/// A file that was made.
#[derive(Debug)]
pub struct Made {
    /// Its part's index in [`InPlacePlan::parts`].
    pub(crate) part: usize,
    /// The channel it was taken from.
    pub(crate) from: StripId,
    /// Where its first frame is in the song.
    pub(crate) tick: Tick,
    pub(crate) file: Imported,
    /// It still sounded at the tail's limit.
    pub(crate) tail_cut: bool,
}

/// What the thread needs that makes the files.
pub(crate) struct Job {
    pub plan: InPlacePlan,
    /// The online media.
    pub media: Vec<MediaFile>,
    /// The media whose audio cannot be used.
    pub lost: BTreeSet<MediaId>,
    /// The song's folder.
    pub root: PathBuf,
    /// The names no new file may have.
    pub reserved: BTreeSet<String>,
    /// The plug-in copies for the first pass. None: the song has none.
    pub copies: Option<Copies>,
    /// The progress at which it cancels itself (test hook).
    pub cancel_at: Option<f32>,
    /// The file whose writing fails (test hook).
    pub fail_import_at: Option<usize>,
}

/// Why there are no files.
enum Stop {
    Cancelled,
    Failed(String),
}

impl From<ModelError> for Stop {
    fn from(e: ModelError) -> Stop {
        Stop::Failed(e.to_string())
    }
}

/// Makes the files. What a failure or a cancel leaves is removed.
pub(crate) fn run(mut job: Job, progress: &AtomicU32, cancel: &AtomicBool) -> Work {
    let prog = Progress {
        cell: progress,
        cancel,
        at: job.cancel_at,
    };
    let mut problems = Vec::new();
    let files = match make(&mut job, &mut problems, &prog) {
        Ok(files) => Ok(files),
        Err(Stop::Cancelled) => return Work::Cancelled,
        Err(Stop::Failed(why)) => Err(why),
    };
    Work::BounceInPlace {
        plan: Box::new(job.plan),
        files,
        problems: super::once(problems),
    }
}

fn make(job: &mut Job, problems: &mut Vec<String>, prog: &Progress<'_>) -> Result<Vec<Made>, Stop> {
    let passes = std::mem::take(&mut job.plan.passes);
    // For the names, which are the same in every pass.
    let Some(doc) = passes.first().map(|p| p.doc.clone()) else {
        return Ok(Vec::new());
    };
    let mut copies = job.copies.take();
    let again = copies.as_ref().map(|c| c.again.clone());
    let mut temps = Owned::default();
    let mut takes: Vec<Take> = Vec::new();
    let n = passes.len() as f32;
    for (i, pass) in passes.into_iter().enumerate() {
        if let (true, Some(again)) = (i > 0, &again) {
            again.ask(pass.doc.clone());
            copies = Some(loop {
                match again.take() {
                    Some(made) => break made.map_err(Stop::Failed)?.into(),
                    None if prog.cancelled() => return Err(Stop::Cancelled),
                    None => std::thread::sleep(POLL),
                }
            });
        }
        let progress = &mut |f| prog.set(0.8 * (i as f32 + f) / n);
        let copies = copies.take();
        takes.extend(render(
            job, &pass, copies, &mut temps, problems, progress, prog,
        )?);
    }
    takes.sort_by_key(|t| t.place);
    let lane = |t: &Take| job.plan.parts.get(t.place.0).map(|p| p.lane);
    let wanted: Vec<_> = takes
        .iter()
        .filter_map(|t| Some((lane(t)?, t.from)))
        .collect();
    let names = bounced_names(&doc, job.plan.seq, &wanted);
    let format = AudioFormat {
        sample_rate: job.plan.rate,
        // The sum of a chain may be louder than full scale.
        depth: BitDepth::Float32,
    };
    let mut written = Owned::default();
    let mut files = Vec::new();
    let n = takes.len().max(1) as f32;
    for (k, (take, name)) in takes.iter().zip(&names).enumerate() {
        let r = if job.fail_import_at == Some(k) {
            Err(MediaError::Io("test".into()))
        } else {
            import_reserved(
                take,
                // The name is all it is used for.
                Path::new(name),
                &job.root,
                format,
                name,
                &job.reserved,
                &mut |f| prog.set(0.8 + 0.2 * (k as f32 + f.clamp(0.0, 1.0)) / n),
                prog.cancel,
            )
        };
        let made = match r {
            Ok(made) => made,
            Err(MediaError::Cancelled) => return Err(Stop::Cancelled),
            Err(e) => return Err(Stop::Failed(format!("{name}: {}", media_words(&e)))),
        };
        written
            .0
            .extend(made.iter().map(|f| job.root.join(&f.path)));
        // Two sides are one file.
        files.extend(made.into_iter().map(|file| Made {
            part: take.place.0,
            from: take.from,
            tick: take.tick,
            file,
            tail_cut: take.tail_cut,
        }));
    }
    if prog.cancelled() {
        return Err(Stop::Cancelled);
    }
    // They are the session's now.
    written.0.clear();
    Ok(files)
}

/// What sounds on one channel while a pass is rendered.
struct Ear {
    /// The frames heard so far.
    at: u64,
    /// Where its part begins.
    first: u64,
    /// The first frame that is written: the first that is not silent in the
    /// part, or a loud one before it.
    from: Option<u64>,
    /// The first loud frame, and the end of the last one before `limit`.
    loud: Option<(u64, u64)>,
    /// Where its tail must end.
    limit: u64,
    /// How long after that it is still listened to.
    look: u64,
    /// It was loud then.
    cut: bool,
}

impl Ear {
    /// How many of these frames, from the first on, no file needs.
    fn hear(&mut self, left: &[f32], right: &[f32]) -> usize {
        let begin = self.at;
        for (l, r) in left.iter().zip(right) {
            let at = self.at;
            self.at += 1;
            let level = l.abs().max(r.abs());
            let loud = level >= TAIL_THRESHOLD;
            if self.from.is_none() && at < self.limit && (loud || level > 0.0 && at >= self.first) {
                self.from = Some(at);
            }
            if !loud {
                continue;
            }
            if at < self.limit {
                let first = self.loud.map_or(at, |(first, _)| first);
                self.loud = Some((first, at + 1));
            } else if at - self.limit < self.look {
                self.cut = true;
            }
        }
        match self.from {
            Some(from) if begin < self.limit => {
                usize::try_from(from.saturating_sub(begin)).unwrap_or(usize::MAX)
            }
            _ => left.len(),
        }
    }
}

/// A part's place in a pass, and where it sounds.
struct Heard {
    /// The channels it takes, in their order.
    channels: Vec<StripId>,
    first: Tick,
    last: Tick,
}

/// Renders one pass. The channels that sounded.
fn render(
    job: &Job,
    pass: &Pass,
    copies: Option<Copies>,
    temps: &mut Owned,
    problems: &mut Vec<String>,
    progress: &mut dyn FnMut(f32),
    prog: &Progress<'_>,
) -> Result<Vec<Take>, Stop> {
    let (doc, seq) = (&pass.doc, job.plan.seq);
    let song = Song {
        doc,
        seq,
        media: &job.media,
        lost: &job.lost,
        root: &job.root,
        rate: job.plan.rate,
    };
    let mut lacks = Lacks::default();
    let Some(factory) = loaded(copies, &song, &mut lacks, problems, prog) else {
        return Err(Stop::Cancelled);
    };
    let s = doc.sequence(seq)?;
    let start = -s.start_offset;
    let rate = f64::from(job.plan.rate);
    // The engine has the same one.
    let table = TempoTable::build(&s.tempo, start, rate);
    let parts = heard(job, pass)?;
    let last = parts.values().map(|h| h.last).max().unwrap_or(start);
    let look = look(rate);
    let cap = job.plan.tail_cap.saturating_add(look);
    let to = window(&table, last, seq_length(doc, seq)?, cap);
    let spec = BounceSpec {
        mix: false,
        stems: pass.strips.iter().map(|(_, s)| *s).collect(),
        stem_point: StemPoint::Pre,
        heard_stems: Vec::new(),
        start,
        end: to.play_end,
        tail_cap: to.tail_cap,
        // An echo may take longer to repeat than any silence it waits for.
        to_cap: true,
    };
    let only = PlayOnly {
        parts: pass.parts.clone(),
        strips: spec.stems.iter().copied().collect(),
    };
    let begin_of = |part: &usize| parts.get(part).map_or(0, |h| table.tick_to_frame(h.first));
    let end = |part: &usize| parts.get(part).map_or(0, |h| table.tick_to_frame(h.last));
    let mut ears: Vec<Ear> = pass
        .strips
        .iter()
        .map(|(part, _)| Ear {
            at: 0,
            first: begin_of(part),
            from: None,
            loud: None,
            limit: end(part).saturating_add(job.plan.tail_cap),
            look,
            cut: false,
        })
        .collect();
    let first_temp = temps.0.len();
    let rendered = render_song(
        &song,
        Some(only),
        &spec,
        (0, 0),
        factory,
        &mut |k, l, r| ears.get_mut(k).map_or(0, |ear| ear.hear(l, r)),
        temps,
        &mut lacks,
        problems,
        progress,
        prog.cancel,
    );
    match rendered {
        Rendered::Done(_) => {}
        Rendered::Cancelled => return Err(Stop::Cancelled),
        Rendered::Failed(why) => return Err(Stop::Failed(why)),
    }
    if let Some(why) = lacking(job, pass, &lacks)? {
        return Err(Stop::Failed(why));
    }
    let edge = (rate * EDGE_FADE_SECONDS).round() as u64;
    let written: Vec<PathBuf> = temps.0.iter().skip(first_temp).cloned().collect();
    let mut out = Vec::new();
    for (((part, strip), ear), temp) in pass.strips.iter().zip(&ears).zip(written) {
        let (Some((loud, gone)), Some(h)) = (ear.loud, parts.get(part)) else {
            temps.remove(&temp);
            continue;
        };
        // What is there before it is loud keeps its level too.
        let sound = ear.from.unwrap_or(loud);
        let tick = begin(&table, start, h.first, sound.saturating_sub(edge));
        let from = table.tick_to_frame(tick);
        let last = table.tick_to_frame(h.last);
        // The ramp comes after the sound, if the limit leaves room for it.
        let to = (gone + edge).max(last).min(ear.limit);
        let order = h.channels.iter().position(|s| s == strip);
        out.push(Take {
            place: (*part, order.unwrap_or(usize::MAX)),
            from: *strip,
            tick,
            temp,
            temp_from: sound,
            rate: job.plan.rate,
            start: from,
            frames: to.saturating_sub(from),
            tail_cut: ear.cut,
        });
    }
    Ok(out)
}

/// Why the files of `pass` are not what the song plays: what its parts are
/// heard through and the render went on without, though it was there when the
/// bounce was planned.
fn lacking(job: &Job, pass: &Pass, lacks: &Lacks) -> Result<Option<String>, ModelError> {
    if lacks.slots.is_empty() && lacks.faulted.is_empty() && lacks.media.is_empty() {
        return Ok(None);
    }
    let plan = &job.plan;
    let failed = &lacks.slots | &lacks.faulted;
    let media = lacks.media.iter();
    let gone = Gone {
        slots: &failed,
        media: &media.map(|m| (*m, OfflineReasonRow::Missing)).collect(),
    };
    let mut lost = Missing::default();
    for i in pass.strips.iter().map(|(i, _)| *i).collect::<BTreeSet<_>>() {
        let (Some(part), Some(was)) = (plan.parts.get(i), plan.depends.parts.get(i)) else {
            continue;
        };
        let part = std::slice::from_ref(part);
        for h in hear(&pass.doc, plan.seq, part, plan.tail_cap)? {
            let new = h.missing(plan.seq, &gone);
            let of = new.slots.iter().filter(|s| !was.missing.slots.contains(s));
            lost.slots.extend(of);
            lost.files
                .extend(new.files.difference(&was.missing.files).copied());
        }
    }
    let slots = lost.slots.iter().copied();
    let (unloaded, stopped) = slots.partition(|s| lacks.slots.contains(s));
    let of_slots = |slots: Vec<PluginInstanceId>| Missing {
        slots,
        ..Missing::default()
    };
    let files = Missing {
        files: lost.files,
        ..Missing::default()
    };
    let whys: Vec<String> = [
        (of_slots(unloaded), "could not load for the bounce"),
        (of_slots(stopped), "stopped working during the bounce"),
        (files, "could not be read"),
    ]
    .into_iter()
    .filter_map(|(of, what)| {
        let names = super::once(of.names(&pass.doc));
        let it = if names.len() == 1 { "it" } else { "them" };
        let way_out = if of.slots.is_empty() {
            String::new()
        } else {
            format!(" To bounce without {it}, bypass {it} first.")
        };
        let names = (!names.is_empty()).then(|| listed(&names))?;
        Some(format!("{names} {what}, so nothing was added.{way_out}"))
    })
    .collect();
    Ok((!whys.is_empty()).then(|| whys.join(" ")))
}

/// What the parts that `pass` takes are in it, by their index in the plan.
fn heard(job: &Job, pass: &Pass) -> Result<BTreeMap<usize, Heard>, ModelError> {
    let (doc, seq): (&Document, _) = (&pass.doc, job.plan.seq);
    let flat: Vec<_> = flatten(doc, seq, None, &ViewFilter::default())?.collect();
    let mut out = BTreeMap::new();
    for i in pass.strips.iter().map(|(i, _)| *i) {
        let Some(part) = job.plan.parts.get(i).filter(|_| !out.contains_key(&i)) else {
            continue;
        };
        let t = taken(doc, seq, part, &flat);
        if let Some((first, last)) = t.span {
            let channels = t.channels.iter().map(|c| c.strip).collect();
            out.insert(
                i,
                Heard {
                    channels,
                    first,
                    last,
                },
            );
        }
    }
    Ok(out)
}

/// The tick a file begins on whose sound needs it to begin no later than
/// frame `from`: the part's `first`, or else the last one that is early
/// enough. The song has none before `start`.
fn begin(table: &TempoTable, start: Tick, first: Tick, from: u64) -> Tick {
    if table.tick_to_frame(first) <= from {
        return first;
    }
    let mut t = table.frame_to_tick(from).max(start);
    while t > start && table.tick_to_frame(t) > from {
        t = t - Tick(1);
    }
    t
}

/// The part of a rendered channel that becomes a file.
struct Take {
    /// Its part's index, and its channel's among the part's.
    place: (usize, usize),
    from: StripId,
    tick: Tick,
    /// What was rendered, from the song's frame `temp_from` on.
    temp: PathBuf,
    temp_from: u64,
    rate: u32,
    /// Its first frame in the song, and how many it has.
    start: u64,
    frames: u64,
    tail_cut: bool,
}

impl MediaImporter for Take {
    fn probe(&self, _: &Path) -> Result<SourceInfo, MediaError> {
        Ok(SourceInfo {
            format_name: "Bounce".into(),
            sample_rate: f64::from(self.rate),
            bits: 32,
            channels: 2,
            frames: self.frames,
        })
    }

    /// Its frames, with silence before and after what was rendered.
    fn decode(
        &self,
        _: &Path,
        _: u32,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
        cancel: &AtomicBool,
    ) -> Result<u64, MediaError> {
        let temp = CafReader::open(&self.temp)?;
        let mut buf = vec![0.0f32; 2 * BLOCK as usize];
        let mut scratch = Vec::new();
        let mut done = 0;
        while done < self.frames {
            if cancel.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled);
            }
            let n = (self.frames - done).min(u64::from(BLOCK));
            let out = buf.get_mut(..2 * n as usize).unwrap_or_default();
            out.fill(0.0);
            let at = self.start + done;
            let before = self.temp_from.saturating_sub(at).min(n);
            if let Some(out) = out.get_mut(2 * before as usize..) {
                let at = (at + before).saturating_sub(self.temp_from);
                let read = temp.read(at, out, &mut scratch)?;
                out.iter_mut().skip(2 * read).for_each(|x| *x = 0.0);
            }
            sink(out)?;
            done += n;
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{InPlaceRequestRow, plan};
    use super::*;
    use core_engine::fixtures::{Builder, Q};
    use core_media::caf::{CafWriter, WriteMode};
    use core_model::event::Fade;

    /// A second of audio at beat 64, and one of silence. What is rendered
    /// before the sound is nowhere, and the silent channel's file is gone.
    #[test]
    fn a_render_keeps_only_what_sounds() {
        const CAP: u64 = 24_000;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut b = Builder::new();
        let (seq, late) = b.sequence("Song", "Late", None).unwrap();
        let quiet = b.lane(seq, "Quiet", None).unwrap();
        std::fs::create_dir(root.join("Media")).unwrap();
        let depth = b.doc().settings().format.depth;
        for (lane, name, beat, level) in [(late, "late", 64, 0.5), (quiet, "quiet", 0, 0.0)] {
            let path = format!("Media/{name}.caf");
            let mut w =
                CafWriter::create(&root.join(&path), 48_000, 2, depth, WriteMode::Normal).unwrap();
            w.write(&[level; 96_000]).unwrap();
            w.finish().unwrap();
            let m = b.media(&path, 48_000, 2).unwrap();
            let none = Fade::default();
            b.region(seq, lane, beat * Q, m, 0, 48_000, 0.0, none, none)
                .unwrap();
        }
        let doc = b.finish();
        let ask = InPlaceRequestRow {
            seq: seq.0,
            lanes: vec![late.0, quiet.0],
            regions: vec![],
        };
        let gone = Gone {
            slots: &BTreeSet::new(),
            media: &BTreeMap::new(),
        };
        let mut plan = plan(&doc, &ask, &gone, CAP).unwrap();
        let passes = std::mem::take(&mut plan.passes);
        let job = Job {
            plan,
            media: crate::media::files(&doc, &root, &BTreeMap::new(), &BTreeSet::new()),
            lost: BTreeSet::new(),
            root: root.clone(),
            reserved: BTreeSet::new(),
            copies: None,
            cancel_at: None,
            fail_import_at: None,
        };
        let (cell, cancel) = (AtomicU32::new(0), AtomicBool::new(false));
        let prog = Progress {
            cell: &cell,
            cancel: &cancel,
            at: None,
        };
        let (mut temps, mut problems) = (Owned::default(), Vec::new());
        let mut takes = Vec::new();
        for pass in &passes {
            let made = render(
                &job,
                pass,
                None,
                &mut temps,
                &mut problems,
                &mut |_| {},
                &prog,
            );
            takes.extend(made.unwrap_or_else(|_| panic!("{problems:?}")));
        }
        assert_eq!((takes.len(), temps.0.len()), (1, 1));
        let at = 64 * 24_000;
        assert!((at..at + 10).contains(&takes[0].temp_from));
        let there = std::fs::read_dir(root.join("Media/.incoming")).unwrap();
        assert_eq!(there.count(), 1);
        let kept = CafReader::open(&takes[0].temp).unwrap().info().frames;
        let most = 48_000 + CAP + u64::from(BLOCK);
        assert!((48_000..=most).contains(&kept), "{kept}");
        // The file begins with the part, and has silence there.
        let mut all = Vec::new();
        let sink = &mut |x: &[f32]| {
            all.extend_from_slice(x);
            Ok(())
        };
        takes[0].decode(Path::new(""), 0, sink, &cancel).unwrap();
        assert_eq!(all.len() as u64, 2 * takes[0].frames);
        assert_eq!(takes[0].start + takes[0].frames, at + 48_000 + 72);
    }
}
