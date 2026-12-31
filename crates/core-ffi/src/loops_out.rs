//! The live looper's loops in what leaves the song (looper design, "Bounce
//! and stems", "Exports").
//!
//! **A bounce** plays what Play from the start plays: the loops that are on,
//! with With Song on, in the sequence they belong to. Its plug-in copies have
//! loop stores of their own; [`fill`] gives them the document's loops, at the
//! bounce's rate, before the first block. A range that begins elsewhere, a
//! pickup included, has at every place what Play from bar 1 has there: the
//! loops are silent before bar 1.
//!
//! **What is left out is said**: by a bounce for loops that Play does not
//! start, by the other exports for every looper whose loops are in none of
//! their files. A looper without loops is never named.

use crate::bounce::{Song, media_words, strip_name};
use crate::media::OfflineReasonRow;
use core_dsp::looper::LayerPcm;
use core_host::builtin::looper::{LayerSound, LoopStore, layer_at_rate};
use core_io::report::{ItemKind, Report};
use core_media::loops::read_layer;
use core_model::document::{Document, MediaItem};
use core_model::groups::vca_muted;
use core_model::ids::{MediaId, PluginInstanceId, SeqId, StripId};
use core_model::looper::{LoopRow, LoopSet};
use core_model::mixer::Output;
use core_model::mixer_rules::audible;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A looper that has loops.
struct Looper<'a> {
    strip: StripId,
    bypass: bool,
    set: &'a LoopSet,
}

/// Every looper of `doc` that has loops.
fn loopers(doc: &Document) -> impl Iterator<Item = Looper<'_>> {
    doc.mixer().slots().filter_map(|(strip, slot)| {
        let set = slot.looper.as_deref().filter(|s| !s.is_empty())?;
        Some(Looper {
            strip,
            bypass: slot.bypass,
            set,
        })
    })
}

/// "Looper on ‹strip› was left out", and how the sentence ends.
fn left_out(doc: &Document, strip: StripId, end: &str) -> String {
    format!("Looper on {} was left out{end}", strip_name(doc, strip))
}

/// The same for a looper whose loops could only be in a file as audio.
fn use_to_track(doc: &Document, strip: StripId) -> String {
    left_out(doc, strip, ". Use To Track first.")
}

/// Why Play in `seq` does not start the loops of `x`, as a sentence.
fn not_played(doc: &Document, seq: SeqId, x: &Looper<'_>) -> Option<String> {
    let end = if !x.set.with_song {
        ": With Song is off.".to_string()
    } else if x.set.seq != seq {
        let name = doc.sequence(x.set.seq).map(|s| s.name.as_str());
        let name = name.unwrap_or("another sequence");
        format!(": its loops belong to {name}.")
    } else {
        return None;
    };
    Some(left_out(doc, x.strip, &end))
}

/// The strips whose sound is in the stem of one of `stems`: those, and what
/// is heard through them. A stem is taken before its own mute and solo.
fn in_stems(doc: &Document, stems: &[StripId]) -> BTreeSet<StripId> {
    let m = doc.mixer();
    let on = audible(m);
    let mut found: BTreeSet<StripId> = stems.iter().copied().collect();
    loop {
        let before = found.len();
        for s in m.strips().values() {
            if s.mute || vca_muted(m, s.id) || !on.contains(&s.id) {
                continue;
            }
            let output = match s.output {
                Output::Master => m.master(),
                Output::Bus(b) => b,
            };
            let sends = s.sends.iter().filter(|x| x.enabled).map(|x| x.target);
            if sends.chain([output]).any(|to| found.contains(&to)) {
                found.insert(s.id);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// What a bounce of `seq` leaves out: a sentence for each looper that Play
/// would not start either. With `stems`, only for those that would be in one
/// of them. One that is bypassed is silent in the song too. The same sentence
/// twice is one with a count, as in the file reports.
pub(crate) fn not_in_bounce(
    doc: &Document,
    seq: SeqId,
    stems: Option<&Vec<StripId>>,
) -> Vec<String> {
    let within = stems.map(|s| in_stems(doc, s));
    let mut said = Report::default();
    for x in loopers(doc).filter(|x| !x.bypass) {
        if within.as_ref().is_none_or(|w| w.contains(&x.strip))
            && let Some(line) = not_played(doc, seq, &x)
        {
            said.add(ItemKind::LeftOut, &line, None);
        }
    }
    let items = said.items.into_iter();
    items
        .map(|i| match i.count {
            1 => i.what,
            n => format!("{} ({n})", i.what),
        })
        .collect()
}

/// Adds the loopers of `doc` to the report of a file that holds no loops.
pub(crate) fn not_in_file(doc: &Document, report: &mut Report) {
    for x in loopers(doc) {
        report.add(ItemKind::LeftOut, &use_to_track(doc, x.strip), None);
    }
}

/// Adds the loopers whose loops are in none of the stems of `strips`, which
/// play `seq`.
pub(crate) fn not_in_stems(doc: &Document, seq: SeqId, strips: &[StripId], report: &mut Report) {
    let within = in_stems(doc, strips);
    for x in loopers(doc) {
        let sounds = x.set.loops.iter().any(|l| l.on && !l.layers.is_empty());
        let there = sounds && !x.bypass && within.contains(&x.strip);
        let line =
            not_played(doc, seq, &x).or_else(|| (!there).then(|| use_to_track(doc, x.strip)));
        if let Some(line) = line {
            report.add(ItemKind::LeftOut, &line, None);
        }
    }
}

/// The media whose audio a looper does not play. One in another format than
/// the project is of no use to a region, but a loop is brought to any rate.
pub(crate) fn lost(offline: &BTreeMap<MediaId, OfflineReasonRow>) -> BTreeSet<MediaId> {
    let lost = offline
        .iter()
        .filter(|(_, why)| **why != OfflineReasonRow::Format);
    lost.map(|(id, _)| *id).collect()
}

/// What is said of a layer whose file cannot be had.
pub(crate) fn offline(name: &str) -> String {
    format!("{name}: the loop's file is offline")
}

/// The audio of `item`, a layer of `row` made at `speed`, at `rate`, and what
/// is wrong with it: a file that is too short is given as far as it goes. Not
/// for the main thread.
pub(crate) fn read_for_loop(
    item: &MediaItem,
    root: &Path,
    row: &LoopRow,
    speed: f32,
    rate: f64,
) -> (Option<LayerPcm>, Option<String>) {
    match read_layer(&root.join(&item.path)) {
        Ok(pcm) => {
            // The media check may have seen it whole.
            let short = (pcm.left.len() as u64) < item.length_frames;
            let why = "the loop's file is shorter than it should be";
            let problem = short.then(|| format!("{}: {why}", item.name));
            let pcm = layer_at_rate(&pcm, row.frames_exact, row.rate, speed, rate);
            (Some(pcm), problem)
        }
        Err(e) => (None, Some(format!("{}: {}", item.name, media_words(&e)))),
    }
}

/// Gives the bounce's own loopers the loops they play, ready at its rate, and
/// the place that Play from the start begins at. Not for the main thread: it
/// reads all their files. Returns a line for each layer that cannot be had,
/// or not all of it; the bounce goes on with what there is. Those that cannot
/// be read are added to `unread`.
pub(crate) fn fill(
    song: &Song<'_>,
    stores: &[(PluginInstanceId, Arc<LoopStore>)],
    unread: &mut BTreeSet<MediaId>,
    cancel: &AtomicBool,
) -> Vec<String> {
    let mut problems = Vec::new();
    let Ok(seq) = song.doc.sequence(song.seq) else {
        return problems;
    };
    let rate = f64::from(song.rate);
    let start = core_engine::bounce::song_start(seq, rate);
    for (id, store) in stores {
        store.play_from(start);
        let Some(slot) = song.doc.plugin_slot(*id).filter(|s| !s.bypass) else {
            continue;
        };
        let set = slot.looper.as_deref();
        let Some(set) = set.filter(|s| s.with_song && s.seq == song.seq) else {
            continue;
        };
        let mut set = set.clone();
        let mut sounds: BTreeMap<MediaId, LayerSound> = BTreeMap::new();
        for row in &mut set.loops {
            // Only what is heard.
            row.layers.truncate(usize::from(row.shown));
            if !row.on {
                row.layers.clear();
                row.shown = 0;
            }
            for l in &row.layers {
                if cancel.load(Ordering::Relaxed) {
                    return problems;
                }
                let Some(item) = song.doc.media().get(&l.media) else {
                    continue;
                };
                if song.lost.contains(&l.media) {
                    problems.push(offline(&item.name));
                    continue;
                }
                // At the bounce's rate here and not in the store, which would
                // begin without it.
                let (pcm, problem) = read_for_loop(item, song.root, row, l.speed, rate);
                problems.extend(problem);
                if let Some(pcm) = pcm {
                    sounds.insert(l.media, LayerSound::new(&pcm));
                } else {
                    unread.insert(l.media);
                }
            }
        }
        store.show(&set, &|id| sounds.get(&id).cloned());
    }
    problems
}
