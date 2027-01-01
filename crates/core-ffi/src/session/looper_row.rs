//! What the panel shows of a looper ([`LooperRow`]) and the shapes of its
//! layers ([`Peaks`]).

use super::looper::{BOTH, index, of, set_of};
use super::{Inner, Session, host};
use crate::looper::{
    LoopOutputChoice, LoopOutputRow, LooperInputRow, LooperLoopRow, LooperRow, LooperView,
};
use core_dsp::looper::{CHUNK_FRAMES, LoopId, LoopSource, SharedChunk};
use core_engine::graph::OverrideSnapshot;
use core_engine::input::MonitorRoute;
use core_engine::schedule::{AutoDest, StripParam};
use core_model::automation::{fader_db, switch_on};
use core_model::document::Document;
use core_model::groups;
use core_model::ids::{MediaId, OutputPathId, PluginInstanceId, SeqId, StripId};
use core_model::lane::{Lane, LaneInput, MonitorMode};
use core_model::looper::LoopSet;
use core_model::marks::lane_strip;
use core_model::mixer::{GAIN_FLOOR_DB, Output, Strip, StripKind};
use core_model::mixer_rules::{loop_outputs, solo_reach};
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

/// The strips whose sound comes through `strip`, itself included: its
/// inserts come before its own mute and fader. What another sends on is let
/// through as in the engine's graph (`Controls::commit`), with `auto`'s
/// values where automation holds a control.
///
/// Beside them: whether a routed loop, which leaves its channel at its
/// looper, comes in too. That is no way for the rest of the channel.
fn feeding(
    doc: &Document,
    strip: StripId,
    auto: Option<&OverrideSnapshot>,
) -> (BTreeSet<StripId>, bool) {
    let mixer = doc.mixer();
    let held = |dest| auto.and_then(|a| a.value(dest));
    let switch = |s: &Strip, p, own: bool| held(AutoDest::Strip(s.id, p)).map_or(own, switch_on);
    let level = |dest, own: f64| held(dest).map_or(own, fader_db);
    let soloed =
        |s: &&Strip| switch(s, StripParam::Solo, s.solo) || groups::vca_soloed(mixer, s.id);
    let solos: Vec<StripId> = (mixer.strips().values().filter(soloed))
        .map(|s| s.id)
        .collect();
    let reach = if solos.is_empty() {
        BTreeMap::new()
    } else {
        solo_reach(mixer)
    };
    let kept = |id: &StripId| {
        let mut reached = solos.iter().filter_map(|s| reach.get(s));
        solos.is_empty() || reached.any(|r| r.contains(id))
    };
    let silent = |s: &Strip| {
        let muted = switch(s, StripParam::Mute, s.mute) || groups::vca_muted(mixer, s.id);
        muted || !kept(&s.id)
    };
    // Where what comes through a strip goes on to.
    let goes_to = |s: &Strip| -> Vec<StripId> {
        if silent(s) {
            return Vec::new();
        }
        let vcas = groups::vcas_of(mixer, s.id).map(|v| level(AutoDest::Vca(v.id), v.gain_db));
        let own = level(AutoDest::Strip(s.id, StripParam::Fader), s.gain_db);
        let open = groups::heard_db(own, groups::vca_sum(vcas)) > GAIN_FLOOR_DB;
        let sends = s.sends.iter().enumerate().filter(|(i, x)| {
            let dest = AutoDest::Send(s.id, u16::try_from(*i).unwrap_or(u16::MAX));
            x.enabled && (x.pre_fader || open) && level(dest, x.level_db) > GAIN_FLOOR_DB
        });
        let to = match s.output {
            Output::Master => mixer.master(),
            Output::Bus(b) => b,
        };
        let output = open.then_some(to);
        sends.map(|(_, x)| x.target).chain(output).collect()
    };
    let to: Vec<(StripId, Vec<StripId>)> = (mixer.strips().values())
        .map(|s| (s.id, goes_to(s)))
        .collect();
    let mut out = BTreeSet::from([strip]);
    loop {
        let before = out.len();
        for (id, to) in &to {
            if to.iter().any(|t| out.contains(t)) {
                out.insert(*id);
            }
        }
        if out.len() == before {
            break;
        }
    }
    let routed = mixer.slots().any(|(on, slot)| {
        let into = |o: Output| match o {
            Output::Master => out.contains(&mixer.master()),
            Output::Bus(b) => out.contains(&b),
        };
        let mut loops = slot.looper.iter().flat_map(|set| &set.loops);
        !slot.bypass
            && loops.any(|l| !l.layers.is_empty() && l.output.is_some_and(into))
            && mixer.strip(on).is_ok_and(|s| !silent(s))
    });
    (out, routed)
}

/// The menu of a loop's outputs for a looper on `strip`.
fn outputs_of(doc: &Document, strip: StripId) -> Vec<LoopOutputChoice> {
    let title = |o: Output| match o {
        Output::Master => "Master".into(),
        Output::Bus(b) => {
            let bus = doc.mixer().strip(b);
            bus.map_or_else(|_| String::new(), |s| s.name.clone())
        }
    };
    let channel = LoopOutputChoice {
        to: LoopOutputRow::Channel,
        title: "This channel".into(),
        allowed: true,
    };
    let others = loop_outputs(doc.mixer(), strip).into_iter();
    let others = others.map(|(o, allowed)| LoopOutputChoice {
        to: Some(o).into(),
        title: title(o),
        allowed,
    });
    std::iter::once(channel).chain(others).collect()
}

/// Whether a track listens to an audio input.
fn has_input(l: &Lane) -> bool {
    matches!(l.input, Some(LaneInput::Audio { .. }))
}

/// Whether a track's audio input is heard now.
fn is_heard(l: &Lane, playing: bool, recording: bool) -> bool {
    let route = MonitorRoute {
        lane: l.id,
        path: l.audio_out.unwrap_or(OutputPathId(0)),
        left: 0,
        right: 0,
        mode: l.monitor,
        armed: l.arm,
    };
    has_input(l) && crate::audio::software_monitoring() && route.heard(playing, recording)
}

/// Whether a track's instrument is played live, as [`host::input_spec`] has
/// it. `silent`: the track itself is muted, or another is soloed. That
/// silences what is played only where it goes through the track's playback:
/// with an effect that is on and acts on that.
fn is_played(l: &Lane, silent: bool) -> bool {
    let in_playback = !l.acts_on.is_input() && l.input_fx.iter().any(|f| !f.bypass);
    matches!(l.input, Some(LaneInput::Midi { .. }))
        && l.monitor != MonitorMode::Off
        && (l.arm || l.monitor == MonitorMode::Input)
        && !(silent && in_playback)
}

/// What a looper has to record.
struct Heard<'a> {
    /// The tracks whose sound comes through its strip.
    lanes: Vec<&'a Lane>,
    /// What a recording that starts now is placed for: an audio input before
    /// an instrument, and either before what the song plays.
    source: LoopSource,
    /// Whether other sound is mixed in, which then lies beside the beat.
    mixed: bool,
}

/// What comes through strip `strip` in `seq`, with what automation holds the
/// mixer at.
fn heard_on<'a>(
    doc: &'a Document,
    strip: StripId,
    seq: SeqId,
    (playing, recording): (bool, bool),
    auto: Option<&OverrideSnapshot>,
) -> Option<Heard<'a>> {
    let s = doc.sequence(seq).ok()?;
    let mixer = doc.mixer();
    let (strips, routed) = feeding(doc, strip, auto);
    let kinds = || {
        strips
            .iter()
            .filter_map(|x| Some(mixer.strip(*x).ok()?.kind))
    };
    // An input without an output is heard on the first one.
    let first = doc.outputs().keys().next().copied();
    let feeds = |l: &&Lane| {
        let path = l.audio_out.or(first.filter(|_| has_input(l)));
        kinds().any(|k| match k {
            StripKind::AudioPath(p) => path == Some(p),
            StripKind::InstrumentOutput(d, _) => l.midi_dest == Some(d),
            _ => false,
        }) || lane_strip(doc, l.id).is_some_and(|s| strips.contains(&s))
    };
    let lanes: Vec<&Lane> = s.lanes.iter().filter(feeds).collect();
    let any_solo = s.lanes.iter().any(|l| l.solo);
    let silent = |l: &Lane| l.mute || (any_solo && !l.solo);
    let of = |l: &Lane| {
        if is_heard(l, playing, recording) {
            LoopSource::LiveAudio
        } else if is_played(l, silent(l)) {
            LoopSource::LiveInstrument
        } else {
            LoopSource::Playback
        }
    };
    let has = |source| lanes.iter().any(|l| of(l) == source);
    let source = [LoopSource::LiveAudio, LoopSource::LiveInstrument]
        .into_iter()
        .find(|s| has(*s))
        .unwrap_or(LoopSource::Playback);
    // Tracks that play the same instrument have no strips of their own.
    let together = |l: &Lane| {
        let strip = lane_strip(doc, l.id);
        let same = |x: &&Lane| of(x) == source && lane_strip(doc, x.id) == strip;
        source == LoopSource::LiveInstrument && lanes.iter().any(same)
    };
    let mixed = source != LoopSource::Playback
        && (routed || lanes.iter().any(|l| of(l) != source && !together(l)));
    Some(Heard {
        lanes,
        source,
        mixed,
    })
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
        let now = (host::transport_playing(id), self.recording.is_some());
        let auto = host::overrides(id);
        let Some(heard) = heard_on(doc, strip, seq, now, auto.as_deref()) else {
            return (None, false, false);
        };
        let own = doc.mixer().strip(strip).map(|x| x.kind);
        if !matches!(own, Ok(StripKind::AudioPath(_))) {
            return (None, false, heard.mixed);
        }
        let hears = |l: &Lane| is_heard(l, now.0, now.1);
        let live = heard.lanes.iter().filter(|l| has_input(l));
        // One that is heard, if any is.
        let input = live.clone().find(|l| hears(l)).or(live.clone().next());
        let row = input.map(|l| LooperInputRow {
            seq: seq.0,
            lane: l.id.0,
            monitoring: l.monitor.into(),
        });
        let deaf = input.is_some_and(|l| !hears(l));
        (row, deaf, heard.mixed)
    }

    /// What a recording that a press starts now on looper `slot` is placed
    /// for.
    pub(super) fn loop_source(&self, id: u64, slot: PluginInstanceId) -> LoopSource {
        let doc = self.doc();
        let strip = doc.mixer().slots().find(|(_, p)| p.id == slot);
        let now = (host::transport_playing(id), self.recording.is_some());
        let auto = host::overrides(id);
        strip
            .zip(self.song_place(id))
            .and_then(|((strip, _), (seq, _))| heard_on(doc, strip, seq, now, auto.as_deref()))
            .map_or(LoopSource::Playback, |heard| heard.source)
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
        let outputs = outputs_of(doc, strip);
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
                output: row.output.into(),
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
            outputs,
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
