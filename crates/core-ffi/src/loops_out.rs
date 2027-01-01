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
//! start, and for those that the channels of its stems do not have; by the
//! other exports for every loop that is in none of their files. A looper
//! without loops is never named, and one whose loops are all left out for the
//! same reason is named once.
//!
//! **A loop with an output of its own** is in the stem of the bus it goes to,
//! not in its channel's, and its channel's mute silences it there too. One
//! that goes to Master is in no channel's stem.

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

impl<'a> Looper<'a> {
    /// Its loops with layers; 0 is Loop 1.
    fn loops(&self) -> impl Iterator<Item = (usize, &'a LoopRow)> + use<'a> {
        let all = self.set.loops.iter().enumerate();
        all.filter(|(_, l)| !l.layers.is_empty())
    }

    /// That `out` of its loops are in none of `stems`, and what to do.
    fn not_in(&self, stems: &Stems, doc: &Document, out: &[usize]) -> Option<String> {
        let which = match out {
            [] => return None,
            [only] if self.loops().count() > 1 => format!(": Loop {}", only + 1),
            _ => String::new(),
        };
        // The stem of a bus would have them.
        let played = out.iter().filter(|i| self.set.starts(**i));
        let mut outputs = played.filter_map(|i| Some(self.set.loops.get(*i)?.output));
        let first = outputs.next().flatten();
        let one_bus = matches!(first, Some(Output::Bus(_))) && outputs.all(|o| o == first);
        let end = if one_bus && !self.bypass && stems.heard.contains(&self.strip) {
            "Choose its bus too, or use To Track first."
        } else {
            "Use To Track first."
        };
        let on = strip_name(doc, self.strip);
        Some(format!("Looper on {on}{which} was left out. {end}"))
    }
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

/// What is in the stems of some strips.
struct Stems {
    /// The strips whose sound is in one of them: those, and what is heard
    /// through them. A stem is taken before its own mute and solo.
    found: BTreeSet<StripId>,
    /// The strips that mutes and solos let through.
    heard: BTreeSet<StripId>,
    master: StripId,
}

impl Stems {
    fn of(doc: &Document, stems: &[StripId]) -> Stems {
        let m = doc.mixer();
        let mut heard = audible(m);
        heard.retain(|id| !vca_muted(m, *id) && m.strip(*id).is_ok_and(|s| !s.mute));
        let mut x = Stems {
            found: stems.iter().copied().collect(),
            heard,
            master: m.master(),
        };
        loop {
            let before = x.found.len();
            for s in m.strips().values().filter(|s| x.heard.contains(&s.id)) {
                let sends = s.sends.iter().filter(|x| x.enabled).map(|x| x.target);
                if sends
                    .chain([x.target(s.output)])
                    .any(|to| x.found.contains(&to))
                {
                    x.found.insert(s.id);
                }
            }
            if x.found.len() == before {
                return x;
            }
        }
    }

    fn target(&self, to: Output) -> StripId {
        match to {
            Output::Master => self.master,
            Output::Bus(b) => b,
        }
    }

    /// Whether what loop `l` of a looper on `strip` plays is in one of them.
    fn have(&self, strip: StripId, l: &LoopRow) -> bool {
        match l.output {
            None => self.found.contains(&strip),
            // The channel's mute acts on it, and is not the stem's own.
            Some(to) => self.heard.contains(&strip) && self.found.contains(&self.target(to)),
        }
    }
}

/// What a bounce of `seq` leaves out: a sentence for each looper that Play
/// would not start either. With `stems`, only for those that would be in one
/// of them, and for the loops of those that are heard in the song and in none
/// of the stems. So is every loop that goes to Master, as no choice of
/// channels has it. A looper that is bypassed is silent in the song too. The
/// same sentence twice is one with a count, as in the file reports.
pub(crate) fn not_in_bounce(
    doc: &Document,
    seq: SeqId,
    stems: Option<&Vec<StripId>>,
) -> Vec<String> {
    let within = stems.map(|s| Stems::of(doc, s));
    let mut said = Report::default();
    for x in loopers(doc).filter(|x| !x.bypass) {
        let concerned = within.as_ref().is_none_or(|w| {
            w.found.contains(&x.strip) || x.loops().any(|(_, l)| w.have(x.strip, l))
        });
        let line = match (not_played(doc, seq, &x), &within) {
            (Some(line), _) => concerned.then_some(line),
            (None, None) => None,
            (None, Some(w)) => {
                let misses = |l: &LoopRow| {
                    let asked = concerned || l.output == Some(Output::Master);
                    asked && w.heard.contains(&x.strip) && !w.have(x.strip, l)
                };
                let out = x.loops().filter(|(i, l)| x.set.starts(*i) && misses(l));
                x.not_in(w, doc, &out.map(|(i, _)| i).collect::<Vec<_>>())
            }
        };
        if let Some(line) = line {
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

/// Adds the loops that are in none of the stems of `strips`, which play
/// `seq`. One that Play does not start is not missed beside one that is there.
pub(crate) fn not_in_stems(doc: &Document, seq: SeqId, strips: &[StripId], report: &mut Report) {
    let within = Stems::of(doc, strips);
    for x in loopers(doc) {
        let there =
            |(i, l): &(usize, &LoopRow)| x.set.starts(*i) && !x.bypass && within.have(x.strip, l);
        let some = x.loops().any(|l| there(&l));
        let out = x
            .loops()
            .filter(|l| !there(l) && (x.set.starts(l.0) || !some));
        let out: Vec<_> = out.map(|(i, _)| i).collect();
        let line = not_played(doc, seq, &x).or_else(|| x.not_in(&within, doc, &out));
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
