//! Bounce in Place: the song sounds the same after it.
//!
//! Each test plays a song from its start with an engine of its own, bounces,
//! plays it again and compares: the old channel with the new one, before the
//! fader and after it, bit for bit; and the main output, bit for bit where
//! one track sounds, and else to within 1e-6, as the channels are then added
//! in another order. In each, the old channel is silent afterwards, and Undo
//! gives the first sound again.
//!
//! The end of a tail below −96 dBFS is not in the file, so from there on both
//! need only be that quiet.
//!
//! One test at a time: the engine host is process-wide.

mod common;
#[path = "common/in_place.rs"]
mod in_place;

use core_engine::backend::AudioBackend;
use core_engine::bounce::{StemPoint, TAIL_THRESHOLD};
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::Q;
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::schedule::EDGE_FADE_SECONDS;
use core_engine::transport::PlayState;
use core_host::PluginHost;
use core_host::builtin::builtin_ref;
use core_media::stream::{DiskMode, MediaFile};
use core_model::automation::{AutomationTarget, SendIndex, fader_norm};
use core_model::command::audio::CrossfadeLength;
use core_model::command::{
    AudioCmd, Command, EventCmd, GroupCmd, LaneCmd, MixerCmd, RegionCmd, SequenceCmd, SettingsCmd,
};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, Fade, FadeShape, LoopCount};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId, VcaId};
use core_model::input_fx::{Arp, InputFx, InputFxKind, VelocityFx};
use core_model::lane::FxActsOn;
use core_model::marks::lane_strip;
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::mixer::{AuxSend, ParamId, PluginFormat, StripKind, Swatch};
use core_model::query::seq_length;
use core_model::shape::SegmentShape;
use core_model::time::Tick;
use in_place::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};
use vizdaw_ffi::{BitDepthRow, JobStateRow, ProjectFormatRow};

type Frames = Vec<[f32; 2]>;

/// Another block than the bounce's, and no divisor of it.
const BLOCK: u32 = 480;

/// What a song sounds like from its start.
#[derive(PartialEq)]
struct Sound {
    master: Frames,
    /// Every channel, before its fader and after it.
    pre: BTreeMap<StripId, Frames>,
    post: BTreeMap<StripId, Frames>,
}

impl Sound {
    fn at(&self, point: StemPoint, strip: StripId) -> &Frames {
        match point {
            StemPoint::Pre => &self.pre[&strip],
            StemPoint::Post => &self.post[&strip],
        }
    }
}

fn loudest(x: &[[f32; 2]]) -> f32 {
    x.as_flattened().iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// Where `x` is silent from: its last frame that is not below −96 dBFS, and
/// one.
fn silent_from(x: &[[f32; 2]]) -> usize {
    let loud = |f: &[f32; 2]| f[0].abs().max(f[1].abs()) >= TAIL_THRESHOLD;
    x.iter().rposition(loud).map_or(0, |i| i + 1)
}

fn sum(a: &[[f32; 2]], b: &[[f32; 2]]) -> Frames {
    let both = a.iter().zip(b);
    both.map(|(a, b)| [a[0] + b[0], a[1] + b[1]]).collect()
}

/// How far `got` is from `want` at most, in which frame.
fn most_off(got: &[[f32; 2]], want: &[[f32; 2]]) -> (f32, usize) {
    assert_eq!(got.len(), want.len());
    let mut most = (0.0, 0);
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        let off = (g[0] - w[0]).abs().max((g[1] - w[1]).abs());
        assert!(off.is_finite(), "frame {i}");
        if off > most.0 {
            most = (off, i);
        }
    }
    most
}

/// `got` is `want` to within `limit` before frame `end`, and from there on
/// both are as good as silent.
#[track_caller]
fn same(got: &[[f32; 2]], want: &[[f32; 2]], end: usize, limit: f32, what: &str) {
    let (off, i) = most_off(&got[..end], &want[..end]);
    println!("{what}: {off:e} off at most, of {}", loudest(want));
    if off > limit {
        let near = |i: usize| got[i] == want[i];
        let n = (0..end).filter(|i| !near(*i)).count();
        let first = (0..end).find(|i| !near(*i)).unwrap();
        panic!(
            "{what}: {off:e} off at frame {i}: {:?} and not {:?}; \
             {n} of {end} frames differ, the first is {first}",
            got[i], want[i]
        );
    }
    let (off, i) = most_off(&got[end..], &want[end..]);
    let i = i + end;
    assert!(
        off < limit + TAIL_THRESHOLD,
        "{what}: {off:e} off at frame {i}, after the tail's end at {end}"
    );
}

/// `got` is `want` under a ramp: each sample is between silence and what it
/// was.
#[track_caller]
fn ramped(got: &[[f32; 2]], want: &[[f32; 2]], what: &str) {
    let both = got.as_flattened().iter().zip(want.as_flattened());
    for (i, (g, w)) in both.enumerate() {
        let within = (w.min(0.0)..=w.max(0.0)).contains(g);
        assert!(within, "{what}: {g} and not {w} in frame {}", i / 2);
    }
}

/// The first `frames` that `doc`, whose folder is `pkg`, plays from its start.
/// The song stops at its end; its tails ring on.
fn play(doc: &Document, seq: SeqId, pkg: &Path, frames: usize, block: u32) -> Sound {
    let rate = doc.settings().format.sample_rate.into();
    let mut host = PluginHost::new(rate, block).unwrap();
    for (_, slot) in doc.mixer().slots() {
        test_bundle(&mut host, &slot.plugin.id);
    }
    test_bundle(&mut host, "vizdaw.test.synth4");
    host.sync(doc);
    let ready = host.wait_ready(Duration::from_secs(60));
    assert!(ready.failed.is_empty(), "{:?}", ready.failed);
    let mut cfg = EngineConfig::new(rate);
    cfg.max_frames = block;
    cfg.disk = DiskMode::Manual;
    let sinks = Box::new(OfflineSinks::new(1 << 16));
    let (mut engine, renderer) = Engine::new(cfg, sinks).unwrap();
    engine.set_insert_factory(Box::new(host.factory()));
    let file = |m: &core_model::document::MediaItem| MediaFile {
        id: m.id,
        path: pkg.join(&m.path),
    };
    engine.set_media(doc.media().values().map(file).collect());
    let report = engine.load(doc, seq).unwrap();
    assert!(report.graph.placeholders.is_empty(), "a plug-in is missing");
    assert!(report.unroutable.is_empty(), "{:?}", report.unroutable);
    let mut out = OfflineBackend::new(rate, block);
    out.start(renderer).unwrap();
    let start = -doc.sequence(seq).unwrap().start_offset;
    engine.locate_tick(start).unwrap();
    engine.set_loop(false).unwrap();
    engine.play_until(seq_length(doc, seq).unwrap()).unwrap();
    let points = [StemPoint::Pre, StemPoint::Post];
    let strips = doc.mixer().order().iter();
    let taps: Vec<_> = strips.flat_map(|s| points.map(|p| (*s, p))).collect();
    out.renderer_mut().unwrap().set_stem_taps(&taps);
    let until = Instant::now() + common::wait_limit();
    // Each with the frames it is late by.
    let mut master: (u64, Frames) = Default::default();
    let mut heard: Vec<(u64, Frames)> = vec![Default::default(); taps.len()];
    let short = |(late, x): &(u64, Frames)| x.len() < frames + *late as usize;
    while short(&master) || heard.iter().any(short) {
        assert!(Instant::now() < until, "it does not play");
        engine.streamer().service();
        out.block(block);
        if master.1.is_empty() && engine.state() == PlayState::Stopped {
            continue;
        }
        let (l, r) = out.output(block);
        master.0 = engine.latency_frames();
        master.1.extend(l.iter().zip(r).map(|(l, r)| [*l, *r]));
        for t in out.renderer_mut().unwrap().stem_taps() {
            let Some(k) = taps.iter().position(|x| *x == (t.strip, t.point)) else {
                continue;
            };
            heard[k].0 = t.arrival;
            let both = t.left.iter().zip(t.right);
            heard[k].1.extend(both.map(|(l, r)| [*l, *r]));
        }
    }
    assert_eq!(engine.take_stream_errors(), vec![]);
    assert_eq!(engine.plugin_faults(), vec![]);
    let on_time = |(late, x): (u64, Frames)| x[late as usize..][..frames].to_vec();
    let mut sound = Sound {
        master: on_time(master),
        pre: BTreeMap::new(),
        post: BTreeMap::new(),
    };
    for ((strip, point), x) in taps.into_iter().zip(heard) {
        let of = match point {
            StemPoint::Pre => &mut sound.pre,
            StemPoint::Post => &mut sound.post,
        };
        of.insert(strip, on_time(x));
    }
    sound
}

fn test_bundle(host: &mut PluginHost, id: &str) {
    if id.starts_with("vizdaw.test.") {
        host.register_path(PluginFormat::Clap, id, test_plugins::bundle());
    }
}

/// How a song is compared.
#[derive(Default)]
struct How {
    /// The song sounds from its first frame, so the region's ramp is on it:
    /// there it is no louder than before.
    at_once: bool,
    /// Several channels are heard: the main output may be 1e-6 off.
    several: bool,
    /// The rest of what plays through the old channel stays there: the old
    /// and the new one are compared together, to within 1e-6.
    shared: bool,
    /// The tracks make no sound where they are.
    unheard: bool,
    /// Other channels that must sound the same, bit for bit.
    others: Vec<StripId>,
    /// It plays in blocks of this size, if not in those of `BLOCK`.
    block: Option<u32>,
}

/// The song before a bounce and after it.
struct Both {
    old: Document,
    now: Document,
    before: Sound,
    after: Sound,
    /// Each old channel and its new one.
    pairs: Vec<(StripId, StripId)>,
    new: Vec<LaneId>,
    block: u32,
}

impl Disk {
    /// The song as it is saved.
    fn song(&self) -> Document {
        self.x.s.save().unwrap();
        core_model::file::load(&self.pkg).unwrap()
    }

    /// The sound of `doc`, a version of the song: `frames` of it.
    fn play(&self, doc: &Document, frames: usize, block: u32) -> Sound {
        play(doc, self.x.seq, &self.pkg, frames, block)
    }

    /// Bounces, and compares all there is to hear.
    #[track_caller]
    fn same(&self, lanes: &[LaneId], regions: &[EventId], how: How) -> Both {
        let old = self.song();
        let job = self.ask(lanes, regions, false).unwrap();
        let row = self.wait(job);
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        assert_eq!(row.problems, Vec::<String>::new());
        let made = self.x.s.debug_in_place_made(job);
        let new = self.x.s.bounce_in_place_report(job).unwrap().new_lanes;
        let new: Vec<_> = new.into_iter().map(LaneId).collect();
        let now = self.song();
        let to = new.iter().map(|l| lane_strip(&now, *l).unwrap());
        let pairs: Vec<_> = made.iter().map(|m| m.1).zip(to).collect();
        assert!(!pairs.is_empty() && pairs.len() == new.len());
        let rate = old.settings().format.sample_rate;
        // To the end of the longer one, and all that rings on after it.
        let end = |doc: &Document| {
            let s = doc.sequence(self.x.seq).unwrap();
            let end = s
                .tempo
                .tick_to_seconds(seq_length(doc, self.x.seq).unwrap());
            end - s.tempo.tick_to_seconds(-s.start_offset)
        };
        let frames = ((end(&old).max(end(&now)) + 2.0) * f64::from(rate)) as usize;
        let block = how.block.unwrap_or(BLOCK);
        let before = self.play(&old, frames, block);
        let after = self.play(&now, frames, block);
        let both = Both {
            old,
            now,
            before,
            after,
            pairs,
            new,
            block,
        };
        both.check(&how, rate);
        self.x.s.undo().unwrap();
        let undone = self.play(&self.song(), frames, block);
        assert!(undone == both.before, "Undo brings the sound back");
        both
    }
}

impl Both {
    #[track_caller]
    fn check(&self, how: &How, rate: u32) {
        let (before, after) = (&self.before, &self.after);
        let edge = (f64::from(rate) * EDGE_FADE_SECONDS).round() as usize;
        let from = if how.at_once { edge } else { 0 };
        let mut ends = Vec::new();
        for (old, new) in &self.pairs {
            // What was taken from the old channel is all it had, or what the
            // new one has now.
            let taken = if how.shared {
                &after.pre[new]
            } else {
                &before.pre[old]
            };
            let end = silent_from(taken).max(from);
            assert!(how.unheard || loudest(taken) > 0.05, "it sounds");
            ends.push(end);
            for point in [StemPoint::Pre, StemPoint::Post] {
                let (was, rest) = (before.at(point, *old), after.at(point, *old));
                let new = after.at(point, *new);
                let what = format!("{point:?}");
                ramped(&new[..from], &was[..from], &what);
                if how.shared {
                    assert!(loudest(rest) > 0.05, "the rest sounds");
                    let now = sum(rest, new);
                    same(&now[from..], &was[from..], end - from, 1e-6, &what);
                } else {
                    same(&new[from..], &was[from..], end - from, 0.0, &what);
                    assert_eq!(loudest(rest), 0.0, "the old channel is silent");
                }
            }
        }
        let limit = if how.several || how.shared { 1e-6 } else { 0.0 };
        // Where the first of the tails is gone.
        let end = *ends.iter().min().unwrap() - from;
        let (now, was) = (&after.master[from..], &before.master[from..]);
        same(now, was, end, limit, "Master");
        ramped(&after.master[..from], &before.master[..from], "Master");
        // From there on, too, where nothing rings on.
        for strip in &how.others {
            assert!(loudest(&before.post[strip]) > 0.05, "{strip:?} sounds");
            for point in [StemPoint::Pre, StemPoint::Post] {
                let (now, was) = (after.at(point, *strip), before.at(point, *strip));
                same(now, was, was.len(), 0.0, &format!("{strip:?} {point:?}"));
            }
        }
    }

    /// The song's main output is another one without `what`, so that the
    /// comparison says something about it.
    #[track_caller]
    fn matters(&self, d: &Disk, what: &str, without: impl FnOnce(&mut Document)) {
        let mut doc = self.old.clone();
        without(&mut doc);
        let other = d.play(&doc, self.before.master.len(), self.block);
        let (off, _) = most_off(&other.master, &self.before.master);
        assert!(off > 0.01, "{what} is not heard: {off}");
    }
}

/// Runs `c` on a song.
fn edit(doc: &mut Document, c: Command) {
    *doc = core_model::command::apply(doc, &c).unwrap().doc;
}

fn point(beat: f64, target: AutomationTarget, value: f64, shape: SegmentShape) -> EventSpec {
    let tick = Tick((beat * Q as f64) as i64);
    EventSpec::new(tick, EventBody::automation_shaped(target, value, shape))
}

/// Automation that moves down and up again, on curves, over the bars from
/// `beat`.
fn moves(target: AutomationTarget, beat: f64) -> Vec<EventSpec> {
    vec![
        point(beat, target, 0.7, SegmentShape::EaseIn { bend: 500 }),
        point(beat + 3.3, target, 0.3, SegmentShape::SCurve { bend: 700 }),
        point(beat + 6.1, target, 0.6, SegmentShape::EaseOut { bend: 300 }),
        point(beat + 7.7, target, 0.45, SegmentShape::Straight),
    ]
}

fn pitched(beat: i64, beats: i64, pitch: u8) -> EventSpec {
    let body = EventBody::note(pitch, 60_000, Tick(beats * Q));
    EventSpec::new(Tick(beat * Q), body)
}

/// A tune of one voice from `beat` on, a note of a beat on each beat.
fn tune(beat: i64, beats: i64, pitch: u8) -> Vec<EventSpec> {
    let step = |i: i64| pitch + [0, 7, 3, 10, 5][(i % 5) as usize];
    (0..beats).map(|i| pitched(beat + i, 1, step(i))).collect()
}

/// A tone that no two samples of are alike.
fn tone(hz: f64, frames: usize) -> Vec<f32> {
    let at = |i: usize| (std::f64::consts::TAU * hz * i as f64 / f64::from(RATE)).sin();
    (0..frames).map(|i| 0.4 * at(i) as f32).collect()
}

fn fade(length_frames: u64) -> Fade {
    Fade {
        length_frames,
        shape: FadeShape::EqualPower,
    }
}

/// A track with an instrument of its own.
#[derive(Clone, Copy)]
struct Track {
    lane: LaneId,
    synth: DestId,
    strip: StripId,
}

impl Song {
    fn track(&mut self, name: &str) -> Track {
        let instrument = plugin("vizdaw.test.synth4", "Test Synth 4-Out");
        let (synth, _) = self.b.plugin_dest(name, instrument).unwrap();
        let strip = self.b.strip_of(StripKind::Instrument(synth)).unwrap();
        let lane = self.b.lane(self.seq, name, Some(synth)).unwrap();
        Track { lane, synth, strip }
    }

    fn mix(&mut self, c: MixerCmd) {
        self.run(Command::Mixer(c));
    }

    fn lane(&mut self, c: LaneCmd) {
        self.run(Command::Lane(c));
    }

    fn fader(&mut self, strip: StripId, gain_db: f64) {
        self.mix(MixerCmd::SetGain { strip, gain_db });
    }

    fn insert(
        &mut self,
        strip: StripId,
        p: core_model::mixer::PluginRef,
        params: &[(u64, f64)],
    ) -> PluginInstanceId {
        let slot = self.b.insert(strip, p).unwrap();
        self.params(slot, params);
        slot
    }

    fn params(&mut self, slot: PluginInstanceId, params: &[(u64, f64)]) {
        let params = params.iter().map(|(id, v)| (ParamId(*id), *v)).collect();
        self.mix(MixerCmd::SetPluginParams { slot, params });
    }

    /// A test echo that repeats every `beats`.
    fn echo(&mut self, strip: StripId, beats: f64) {
        let echo = plugin("vizdaw.test.echo", "Test Echo");
        self.insert(strip, echo, &[(GAIN, beats)]);
    }

    /// A compressor on `on` that `from` presses down.
    fn duck(&mut self, on: StripId, from: StripId) -> PluginInstanceId {
        let slot = self.key(on, from, builtin_ref("compressor").unwrap());
        // Its Sidechain Pump.
        self.params(slot, &[(1, -30.0), (2, 8.0), (4, 1.0), (5, 150.0)]);
        slot
    }

    fn send(&mut self, strip: StripId, to: StripId, level_db: f64, pre_fader: bool) {
        let send = AuxSend {
            level_db,
            pre_fader,
            ..AuxSend::new(to)
        };
        self.mix(MixerCmd::AddSend { strip, send });
    }

    fn vca(&mut self, members: Vec<StripId>) -> VcaId {
        self.run(Command::Groups(GroupCmd::NewVca {
            name: "All".into(),
            colour: Swatch::Red,
            members,
        }));
        *self.b.doc().mixer().vcas().keys().next_back().unwrap()
    }

    fn flags(&mut self, lane: LaneId, mute: bool, solo: bool) {
        let seq = self.seq;
        self.lane(LaneCmd::SetFlags {
            seq,
            lane,
            mute: Some(mute),
            solo: Some(solo),
            arm: None,
        });
    }

    fn format(&mut self, sample_rate: u32, depth: BitDepth) {
        let format = AudioFormat { sample_rate, depth };
        if format == self.b.doc().settings().format {
            return;
        }
        let swaps = Vec::new();
        self.run(Command::Settings(SettingsCmd::SetFormat { format, swaps }));
    }

    /// `length` frames of file `name` from `offset` on.
    fn piece(
        &mut self,
        lane: LaneId,
        name: &str,
        tick: i64,
        (offset, length): (u64, u64),
        (fade_in, fade_out): (u64, u64),
    ) -> EventId {
        let m = self.b.media(&format!("Media/{name}.caf"), 96_000, 2);
        let (m, seq) = (m.unwrap(), self.seq);
        let (a, z) = (fade(fade_in), fade(fade_out));
        let r = self.b.region(seq, lane, tick, m, offset, length, 0.0, a, z);
        r.unwrap()
    }

    /// A kick: short notes on every beat from `beat` on.
    fn kick(&mut self, beat: i64, beats: i64) -> Track {
        let kick = self.track("Kick");
        let hit = |i: i64| {
            let body = EventBody::note(36, 60_000, Tick(Q / 5));
            EventSpec::new(Tick((beat + i) * Q), body)
        };
        self.notes(kick.lane, (0..beats).map(hit).collect());
        kick
    }
}

fn several() -> How {
    How {
        several: true,
        ..How::default()
    }
}

/// The only one with a sound on the song's first frame.
#[test]
fn a_plain_synth_track() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    s.notes(pad, tune(0, 16, 50));
    let d = s.saved(&[]);
    let at_once = How {
        at_once: true,
        ..How::default()
    };
    d.same(&[pad], &[], at_once);
    done(d.x);
}

#[test]
fn an_audio_track_with_fades() {
    let _g = serial();
    let mut s = Song::played();
    let seq = s.seq;
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.flags(s.pad, true, false);
    s.piece(vox, "low", Q, (1_000, 72_000), (4_800, 0));
    // Two beats later, a beat before that one ends.
    let high = s.piece(vox, "high", 3 * Q, (500, 90_000), (0, 9_600));
    s.run(Command::Audio(AudioCmd::Crossfade {
        event: high,
        length: CrossfadeLength::Frames(20_000),
        shape: FadeShape::SCurve,
    }));
    // Each side has a tone of its own.
    let sides = |left, right| [tone(left, 96_000), tone(right, 96_000)];
    let d = s.saved_in_stereo(&[
        ("low".into(), sides(311.0, 467.3)),
        ("high".into(), sides(1_234.5, 822.1)),
    ]);
    let b = d.same(&[vox], &[], How::default());
    b.matters(&d, "the crossfade", |doc| {
        let c = AudioCmd::RemoveCrossfade { event: high };
        edit(doc, Command::Audio(c));
        let none = Fade::default();
        let (event, fade_in, fade_out) = (high, none, none);
        edit(
            doc,
            Command::Audio(AudioCmd::SetFades {
                event,
                fade_in,
                fade_out,
            }),
        );
    });
    done(d.x);
}

#[test]
fn fader_pan_and_send_moves() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, tune(1, 6, 50));
    s.echo(strip, 1.0);
    let bus = s.b.bus("Side").unwrap();
    s.send(strip, bus, -6.0, false);
    // The last points come when only the echo is left.
    for (target, beat) in [
        (AutomationTarget::StripFader(strip), 2.0),
        (AutomationTarget::StripPan(strip), 1.4),
        (AutomationTarget::SendLevel(strip, SendIndex(0)), 3.2),
    ] {
        s.notes(pad, moves(target, beat));
    }
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], How::default());
    let end = silent_from(&b.before.pre[&strip]);
    let (now, was) = (&b.after.post[&bus], &b.before.post[&bus]);
    assert!(loudest(was) > 0.05);
    same(now, was, end, 0.0, "the bus");
    let points = |doc: &Document| {
        let take = doc.lane(d.x.seq, b.new[0]).unwrap().active().unwrap();
        let is = |e: &&core_model::event::Event| matches!(e.body, EventBody::Automation { .. });
        take.events.values().filter(is).count()
    };
    assert_eq!(points(&b.now), 12);
    b.matters(&d, "the automation", |doc| {
        let strips = vec![strip];
        let mode = core_model::automation::AutomationMode::Off;
        edit(
            doc,
            Command::Mixer(MixerCmd::SetAutomationMode { strips, mode }),
        );
    });
    done(d.x);
}

/// A knob of the track's own plug-in moves. A plug-in gets its moves once a
/// block, so the song plays in the bounce's blocks.
#[test]
fn a_knob_of_its_own_plug_in() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, tune(1, 12, 50));
    let slot = s.gain(strip, 1.0);
    let knob = AutomationTarget::PluginParam(slot, ParamId(GAIN));
    s.notes(pad, moves(knob, 2.0));
    let d = s.saved(&[]);
    let block = Some(vizdaw_ffi::bounce::BLOCK);
    let b = d.same(
        &[pad],
        &[],
        How {
            block,
            ..How::default()
        },
    );
    b.matters(&d, "the knob's moves", |doc| without_moves(doc, knob));
    done(d.x);
}

#[test]
fn a_shared_reverb() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, tune(1, 7, 50));
    let bass = s.track("Bass");
    s.notes(bass.lane, tune(2, 9, 33));
    let bus = s.b.bus("Reverb").unwrap();
    s.insert(bus, builtin_ref("reverb").unwrap(), &[(2, 100.0)]);
    s.fader(strip, -9.0);
    s.send(strip, bus, -4.0, true);
    s.send(strip, bus, -7.0, false);
    s.send(bass.strip, bus, -5.0, false);
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], several());
    // The bus adds the same sends in another order.
    let (now, was) = (&b.after.post[&bus], &b.before.post[&bus]);
    assert!(loudest(was) > 0.05);
    same(now, was, was.len(), 1e-6, "the reverb");
    for index in 0..2 {
        b.matters(&d, "a send", |doc| {
            edit(doc, Command::Mixer(MixerCmd::RemoveSend { strip, index }));
        });
    }
    done(d.x);
}

#[test]
fn a_long_tail() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, tune(8, 8, 50));
    s.echo(strip, 1.0);
    s.fader(strip, -3.0);
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], How::default());
    let end = silent_from(&b.before.pre[&strip]) as u64;
    assert!(end > 28 * BEAT, "it rings on for bars: {end}");
    done(d.x);
}

#[test]
fn a_ducked_pad() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, vec![pitched(1, 3, 50)]);
    s.echo(strip, 1.0);
    let kick = s.kick(1, 15);
    let slot = s.duck(strip, kick.strip);
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], several());
    b.matters(&d, "the kick's ducking", |doc| {
        let source = None;
        edit(doc, Command::Mixer(MixerCmd::SetSidechain { slot, source }));
    });
    done(d.x);
}

#[test]
fn a_kick_that_ducks_the_bass() {
    let _g = serial();
    let mut s = Song::new();
    let (bass, strip) = (s.pad, s.strip);
    s.notes(bass, vec![pitched(1, 15, 33)]);
    let kick = s.kick(2, 12);
    // It is heard by what comes after its fader.
    s.fader(kick.strip, -2.0);
    let slot = s.duck(strip, kick.strip);
    let d = s.saved(&[]);
    let others = vec![strip];
    let several = true;
    let b = d.same(
        &[kick.lane],
        &[],
        How {
            several,
            others,
            ..How::default()
        },
    );
    let key = b.now.plugin_slot(slot).unwrap().sidechain;
    assert_eq!(key, Some(b.pairs[0].1));
    b.matters(&d, "the kick's ducking", |doc| {
        let source = None;
        edit(doc, Command::Mixer(MixerCmd::SetSidechain { slot, source }));
    });
    done(d.x);
}

#[test]
fn a_muted_key() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, vec![pitched(1, 6, 50)]);
    let kick = s.kick(1, 8);
    s.duck(strip, kick.strip);
    s.flags(kick.lane, true, false);
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], How::default());
    b.matters(&d, "the kick's mute", |doc| {
        let (seq, lane) = (d.x.seq, kick.lane);
        let (mute, solo, arm) = (Some(false), None, None);
        edit(
            doc,
            Command::Lane(LaneCmd::SetFlags {
                seq,
                lane,
                mute,
                solo,
                arm,
            }),
        );
    });
    done(d.x);
}

/// The song without the points that move `target`.
fn without_moves(doc: &mut Document, target: AutomationTarget) {
    let moves = |e: &&core_model::event::Event| matches!(e.body, EventBody::Automation { target: t, .. } if t == target);
    let lanes = doc.sequences().values().flat_map(|s| &s.lanes);
    let events = lanes
        .flat_map(|l| l.active())
        .flat_map(|t| t.events.values());
    let events: Vec<_> = events.filter(moves).map(|e| e.id).collect();
    assert!(!events.is_empty());
    edit(doc, Command::Event(EventCmd::Delete { events }));
}

#[test]
fn the_master_ridden_from_the_pad() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    s.notes(pad, tune(1, 12, 50));
    let master = AutomationTarget::StripFader(s.b.doc().mixer().master());
    s.notes(pad, moves(master, 2.0));
    let bass = s.track("Bass");
    s.notes(bass.lane, tune(1, 15, 33));
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], several());
    b.matters(&d, "the master's moves", |doc| without_moves(doc, master));
    done(d.x);
}

#[test]
fn a_vca_ridden_from_the_pad() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, tune(1, 12, 50));
    let bass = s.track("Bass");
    s.notes(bass.lane, tune(1, 15, 33));
    s.run(Command::Groups(GroupCmd::NewGroup {
        name: "Both".into(),
        colour: Swatch::Green,
        members: vec![strip, bass.strip],
    }));
    let vca = s.vca(vec![strip, bass.strip]);
    let target = AutomationTarget::VcaFader(vca);
    s.notes(pad, moves(target, 2.0));
    let d = s.saved(&[]);
    let others = vec![bass.strip];
    let several = true;
    let b = d.same(
        &[pad],
        &[],
        How {
            several,
            others,
            ..How::default()
        },
    );
    b.matters(&d, "the VCA's moves", |doc| without_moves(doc, target));
    // The new channel is in the group and under the VCA.
    let new = b.pairs[0].1;
    let mixer = b.now.mixer();
    assert!(mixer.vca(vca).unwrap().members.contains(&new));
    assert!(mixer.groups().values().all(|g| g.members.contains(&new)));
    done(d.x);
}

#[test]
fn a_soloed_pad() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    s.notes(pad, tune(1, 6, 50));
    let bass = s.track("Bass");
    s.notes(bass.lane, tune(1, 7, 33));
    s.flags(pad, false, true);
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], How::default());
    for sound in [&b.before, &b.after] {
        assert_eq!(loudest(&sound.post[&bass.strip]), 0.0);
        assert!(loudest(&sound.master) > 0.05);
    }
    done(d.x);
}

#[test]
fn a_muted_pad() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, tune(1, 6, 50));
    s.flags(pad, true, false);
    let d = s.saved(&[]);
    let unheard = true;
    let b = d.same(
        &[pad],
        &[],
        How {
            unheard,
            ..How::default()
        },
    );
    assert_eq!(loudest(&b.before.master), 0.0);
    assert_eq!(loudest(&b.after.master), 0.0);
    // The new track is what the old one would have been.
    let unmuted = |doc: &Document, lane| {
        let mut doc = doc.clone();
        let (seq, mute) = (d.x.seq, Some(false));
        let (solo, arm) = (None, None);
        edit(
            &mut doc,
            Command::Lane(LaneCmd::SetFlags {
                seq,
                lane,
                mute,
                solo,
                arm,
            }),
        );
        d.play(&doc, b.before.master.len(), b.block)
    };
    let was = unmuted(&b.old, pad);
    // The file is there again.
    d.x.s.redo().unwrap();
    let now = unmuted(&b.now, b.new[0]);
    assert!(loudest(&was.pre[&strip]) > 0.05);
    assert!(was.pre[&strip] == now.pre[&b.pairs[0].1]);
    assert!(was.master == now.master);
    done(d.x);
}

#[test]
fn some_regions_muted() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let ids = [1, 5, 9].map(|beat| s.region(pad, beat, 2));
    s.mute(ids[1]);
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], How::default());
    let of = |beat: usize| &b.after.master[beat * BEAT as usize..][..BEAT as usize];
    assert_eq!(
        [1, 5, 9].map(|beat| loudest(of(beat)) > 0.05),
        [true, false, true]
    );
    done(d.x);
}

#[test]
fn two_tracks_at_once() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    s.notes(pad, tune(1, 6, 50));
    let bass = s.track("Bass");
    s.notes(bass.lane, tune(2, 9, 33));
    s.fader(strip, -5.0);
    s.fader(bass.strip, -1.0);
    let d = s.saved(&[]);
    let b = d.same(&[pad, bass.lane], &[], several());
    assert_eq!([b.pairs[0].0, b.pairs[1].0], [strip, bass.strip]);
    done(d.x);
}

/// Half as loud, and an echo: what comes out is the sum of what goes in.
fn linear_chain(s: &mut Song, strip: StripId) {
    s.gain(strip, 0.5);
    s.echo(strip, 0.7);
    s.fader(strip, -2.0);
}

fn shared() -> How {
    How {
        shared: true,
        ..How::default()
    }
}

/// The synth has one voice, so the two tracks play in turn.
#[test]
fn a_shared_synth() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip, synth) = (s.pad, s.strip, s.synth);
    linear_chain(&mut s, strip);
    let bass = s.b.lane(s.seq, "Bass", Some(synth)).unwrap();
    for beat in [1, 5, 9] {
        s.notes(pad, tune(beat, 2, 50));
        s.notes(bass, tune(beat + 2, 2, 33));
    }
    let d = s.saved(&[]);
    d.same(&[pad], &[], shared());
    done(d.x);
}

#[test]
fn four_outputs() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, dest) = (s.pad, s.synth);
    let mut strips = vec![s.strip];
    for index in 1..4 {
        let name = format!("Synth {}", index + 1);
        s.mix(MixerCmd::AddInstrumentOutput { dest, index, name });
        let kind = StripKind::InstrumentOutput(dest, index);
        strips.push(s.b.strip_of(kind).unwrap());
    }
    for (k, strip) in (0u8..).zip(&strips) {
        s.fader(*strip, -3.0 * f64::from(k) - 1.0);
        let on = |e: EventSpec| EventSpec {
            group_channel: Some((0, k)),
            ..e
        };
        let tune = tune(1 + i64::from(k), 5, 40 + 5 * k);
        s.notes(pad, tune.into_iter().map(on).collect());
    }
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], several());
    assert_eq!(b.pairs.iter().map(|p| p.0).collect::<Vec<_>>(), strips);
    done(d.x);
}

/// The source's fader and pan move too: they act on the same sound though
/// the new channel is not late.
#[test]
fn latency() {
    let _g = serial();
    for moving in [false, true] {
        let mut s = Song::new();
        let (pad, strip) = (s.pad, s.strip);
        s.notes(pad, tune(1, 12, 50));
        let bass = s.track("Bass");
        s.notes(bass.lane, tune(1, 13, 33));
        for (strip, frames) in [(strip, 512.0), (strip, 1_000.0), (bass.strip, 300.0)] {
            let slot = s.gain(strip, 0.9);
            s.params(slot, &[(LATENCY, frames)]);
        }
        if moving {
            s.notes(pad, moves(AutomationTarget::StripFader(strip), 2.0));
            s.notes(pad, moves(AutomationTarget::StripPan(strip), 2.6));
        }
        let d = s.saved(&[]);
        let doc = d.song();
        let late = doc.mixer().slots().map(|(_, p)| {
            let slot = d.x.s.plugin_slots().unwrap();
            let row = slot.into_iter().find(|r| r.id == p.id.0).unwrap();
            row.latency
        });
        assert_eq!(late.sum::<u32>(), 1_812);
        println!("moving: {moving}");
        let others = vec![bass.strip];
        let several = true;
        d.same(
            &[pad],
            &[],
            How {
                several,
                others,
                ..How::default()
            },
        );
        done(d.x);
    }
}

#[test]
fn an_arpeggio_and_velocity_moves() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad, synth) = (s.seq, s.pad, s.synth);
    // Its notes are as loud as they are played.
    let doc = s.b.doc();
    let slot = match &doc.instruments()[&synth].kind {
        core_model::document::DestKind::PluginInstrument { slot } => slot.id,
        k => panic!("{k:?}"),
    };
    s.params(slot, &[(GAIN, 2.0)]);
    s.notes(
        pad,
        vec![pitched(1, 6, 50), pitched(1, 6, 57), pitched(3, 6, 62)],
    );
    let softer = VelocityFx {
        scale: 80,
        ..VelocityFx::default()
    };
    let chain = vec![
        InputFx::new(InputFxKind::Arpeggiator(Arp::default())),
        InputFx::new(InputFxKind::Velocity(softer)),
    ];
    s.lane(LaneCmd::SetInputFx {
        seq,
        lane: pad,
        chain,
    });
    let acts_on = FxActsOn::Playback;
    s.lane(LaneCmd::SetFxActsOn {
        seq,
        lane: pad,
        acts_on,
    });
    let target = AutomationTarget::VelocityScale(synth);
    s.notes(pad, moves(target, 1.0));
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], How::default());
    b.matters(&d, "the velocity moves", |doc| without_moves(doc, target));
    b.matters(&d, "the arpeggio", |doc| {
        let (seq, lane, chain) = (d.x.seq, pad, Vec::new());
        edit(doc, Command::Lane(LaneCmd::SetInputFx { seq, lane, chain }));
    });
    done(d.x);
}

#[test]
fn tempo_and_meter_changes() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    // In the middle of a note, too.
    let half = 6 * Q + Q / 2;
    s.b.tempo(seq, &[(0, 120, false), (half, 90, false)])
        .unwrap();
    let at = |tick, num, den| MeterEntry {
        tick: Tick(tick),
        meter: Meter { num, den },
        key: KeySig {
            sharps: 0,
            minor: false,
        },
    };
    let meter = MeterMap::new(vec![at(0, 4, 4), at(12 * Q, 7, 8)]).unwrap();
    s.run(Command::Sequence(SequenceCmd::SetMeter { seq, meter }));
    s.notes(pad, tune(1, 16, 50));
    s.notes(pad, moves(AutomationTarget::StripFader(strip), 5.0));
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.piece(vox, "tone", 5 * Q, (0, 96_000), (0, 0));
    let late = s.track("Late");
    s.notes(late.lane, tune(9, 4, 33));
    let d = s.saved(&[("tone", &tone(441.7, 96_000))]);
    d.same(&[pad, vox, late.lane], &[], several());
    done(d.x);
}

#[test]
fn a_pickup() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    let offset = Tick(4 * Q);
    s.run(Command::Sequence(SequenceCmd::SetStartOffset {
        seq,
        offset,
    }));
    s.b.tempo(seq, &[(0, 97, false)]).unwrap();
    s.notes(pad, tune(-3, 9, 50));
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], How::default());
    let bar_1 = 4 * u64::from(RATE) * 60 / 97;
    assert!(loudest(&b.after.master[..bar_1 as usize]) > 0.05);
    done(d.x);
}

#[test]
fn a_reference() {
    let _g = serial();
    let mut s = Song::new();
    let (song, pad, synth) = (s.seq, s.pad, s.synth);
    let bass = s.track("Bass");
    let (riff, one) = s.b.sequence("Riff", "One", Some(synth)).unwrap();
    let two = s.b.lane(riff, "Two", Some(bass.synth)).unwrap();
    s.b.events(riff, one, tune(0, 3, 50)).unwrap();
    s.b.events(riff, two, tune(1, 3, 33)).unwrap();
    s.b.reference(song, pad, 2 * Q, riff, 3, 5).unwrap();
    s.fader(bass.strip, -4.0);
    let d = s.saved(&[]);
    let b = d.same(&[pad], &[], several());
    assert_eq!(b.pairs.len(), 2);
    done(d.x);
}

#[test]
fn one_region_of_three() {
    let _g = serial();
    let mut s = Song::new();
    let (pad, strip) = (s.pad, s.strip);
    linear_chain(&mut s, strip);
    let ids = [1, 5, 9].map(|beat| s.region(pad, beat, 2));
    let d = s.saved(&[]);
    let b = d.same(&[], &ids[1..2], shared());
    assert!(!b.now.lane(d.x.seq, pad).unwrap().mute);
    done(d.x);
}

#[test]
fn at_44100() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    s.format(44_100, BitDepth::Int24);
    s.notes(pad, tune(1, 15, 50));
    let d = s.saved(&[]);
    d.same(&[pad], &[], How::default());
    done(d.x);
}

/// A song's own files have its depth. A bounced one keeps the engine's
/// samples, whatever that is.
#[test]
fn the_songs_bit_depth_does_not_matter() {
    let _g = serial();
    for depth in [BitDepth::Int16, BitDepth::Int24, BitDepth::Float32] {
        let mut s = Song::new();
        let (seq, pad, strip) = (s.seq, s.pad, s.strip);
        s.format(RATE, depth);
        // Hotter than full scale, which only float holds.
        s.notes(pad, tune(1, 5, 50));
        s.gain(strip, 2.0);
        s.gain(strip, 2.0);
        s.gain(strip, 2.0);
        s.fader(strip, -9.0);
        let vox = s.b.lane(seq, "Vox", None).unwrap();
        s.piece(vox, "tone", 2 * Q, (0, 96_000), (700, 700));
        let d = s.saved(&[("tone", &tone(441.7, 96_000))]);
        println!("{depth:?}");
        let b = d.same(&[pad, vox], &[], several());
        assert!(loudest(&b.before.pre[&strip]) > 1.5);
        done(d.x);
    }
}

/// Changing the song's format is what converts a bounced file. Each sample is
/// then rounded, so up to half a step off, and 16 bits have a step of dither.
#[test]
fn a_bounce_converted_to_the_songs_bit_depth() {
    let _g = serial();
    for (depth, bits, steps) in [(BitDepthRow::Int24, 24, 0.5), (BitDepthRow::Int16, 16, 1.5)] {
        let mut s = Song::new();
        let (pad, strip) = (s.pad, s.strip);
        s.format(RATE, BitDepth::Float32);
        s.notes(pad, tune(1, 5, 50));
        let d = s.saved(&[]);
        let b = d.same(&[pad], &[], How::default());
        d.x.s.redo().unwrap();
        let sample_rate = RATE;
        let format = ProjectFormatRow { sample_rate, depth };
        let row = d.wait(d.x.s.set_project_format(format).unwrap());
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        let now = d.play(&d.song(), b.before.master.len(), b.block);
        let (off, _) = most_off(&now.pre[&b.pairs[0].1], &b.before.pre[&strip]);
        let step = 0.5f32.powi(bits - 1);
        println!("{bits} bits: {off:e} off, {} steps", off / step);
        assert!(off > 0.0, "it was converted");
        assert!(off <= steps * step, "{off:e}");
        done(d.x);
    }
}

/// A track that repeats a bar with an audio region in it, and one whose
/// MIDI regions repeat: a number of times, and until the next.
#[test]
fn looped_audio_and_midi_regions() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    let ids = [1, 9, 15].map(|beat| s.region(pad, beat, 2));
    for (id, loop_count) in ids.into_iter().zip([LoopCount::Count(3), LoopCount::Fill]) {
        let regions = vec![id];
        s.run(Command::Region(RegionCmd::SetLoop {
            regions,
            loop_count,
        }));
    }
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.piece(vox, "tone", Q, (0, 60_000), (300, 300));
    s.lane(LaneCmd::SetLength {
        seq,
        lane: vox,
        length: Some(Tick(4 * Q)),
        looped: true,
        locked: false,
    });
    let d = s.saved(&[("tone", &tone(441.7, 96_000))]);
    let b = d.same(&[pad, vox], &[], several());
    // Each still sounds in the last bar.
    for (old, _) in &b.pairs {
        assert!(loudest(&b.before.pre[old][13 * BEAT as usize..]) > 0.05);
    }
    done(d.x);
}

/// The pad's moves are in a sequence that it plays again and again, while
/// the bass's track rides a VCA that both are under.
#[test]
fn a_pattern_of_moves_and_a_vca() {
    let _g = serial();
    let mut s = Song::new();
    let (song, pad, strip) = (s.seq, s.pad, s.strip);
    s.notes(pad, tune(1, 15, 50));
    let bass = s.track("Bass");
    s.notes(bass.lane, tune(1, 15, 33));
    let fader = AutomationTarget::StripFader(strip);
    let (pattern, inner) = s.b.sequence("Pattern", "Moves", None).unwrap();
    let ease = SegmentShape::EaseOut { bend: 600 };
    let events = vec![
        point(0.0, fader, fader_norm(-1.0), ease),
        point(1.5, fader, fader_norm(-20.0), SegmentShape::Hold),
        point(3.0, fader, fader_norm(-6.0), SegmentShape::Straight),
    ];
    s.b.events(pattern, inner, events).unwrap();
    s.b.reference(song, pad, 0, pattern, 4, 0).unwrap();
    let vca = s.vca(vec![strip, bass.strip]);
    let ride = AutomationTarget::VcaFader(vca);
    s.notes(bass.lane, moves(ride, 3.0));
    let d = s.saved(&[]);
    let others = vec![bass.strip];
    let several = true;
    let b = d.same(
        &[pad],
        &[],
        How {
            several,
            others,
            ..How::default()
        },
    );
    b.matters(&d, "the pattern", |doc| without_moves(doc, fader));
    b.matters(&d, "the VCA's moves", |doc| without_moves(doc, ride));
    done(d.x);
}
