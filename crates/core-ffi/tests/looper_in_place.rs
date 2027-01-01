//! Bounce in Place with loops that have an output of their own: the song
//! sounds the same after it, or it says what differs.
//!
//! The song is bounced to a file before and after, which plays its loops as
//! Play does (`looper_routes.rs`).
//!
//! One test at a time: the engine host is process-wide.

mod common;
#[path = "common/in_place.rs"]
mod in_place;

use core_engine::fixtures::Q;
use core_host::builtin::builtin_ref;
use core_host::builtin::looper::looper_ref;
use core_media::caf::{CafWriter, WriteMode};
use core_model::automation::AutomationTarget;
use core_model::command::looper::{LoopChange, LooperCmd, NewLoop};
use core_model::command::{Command, GroupCmd, MixerCmd, NewMedia};
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::ids::{EventId, LaneId, PluginInstanceId, StepRowId, StripId};
use core_model::looper::{LoopStopAt, LoopUnit};
use core_model::mixer::{AuxSend, Output, ParamId, StripKind, Swatch};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::query::seq_length;
use core_model::time::Tick;
use in_place::*;
use std::path::Path;
use std::sync::Arc;
use vizdaw_ffi::host::reset_host;
use vizdaw_ffi::pattern::PatternEdit;
use vizdaw_ffi::recovery::{recovery_check, set_autosave_interval_ms, set_support_dir};
use vizdaw_ffi::session::simulate_crash;
use vizdaw_ffi::{
    BitDepthRow, BounceRequestRow, EditCommand, JobStateRow, LaneEdit, OpenOptions, PresetFrom,
    Session,
};

type Frames = Vec<[f32; 2]>;

/// Four bars.
const SONG: usize = 16 * BEAT as usize;

/// The song, and the files of its loops.
struct Loops {
    s: Song,
    files: Vec<(String, Vec<f32>)>,
}

/// A track with an instrument of its own.
#[derive(Clone, Copy)]
struct Track {
    lane: LaneId,
    strip: StripId,
}

/// Never the same twice, at −14 dB.
fn noise(seed: u64) -> impl Fn(usize) -> f32 {
    move |i| {
        let mut x = (i as u64 ^ (seed << 40)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((x >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * 0.2
    }
}

impl Loops {
    /// "Pad" plays from beat 1 to 13, and "End" keeps the song going for four
    /// bars.
    fn new() -> Loops {
        let mut s = Song::new();
        let pad = s.pad;
        let tune = |i: i64| {
            let pitch = 50 + [0, 7, 3, 10][(i % 4) as usize];
            EventSpec::new(Tick((1 + i) * Q), EventBody::note(pitch, 60_000, Tick(Q)))
        };
        s.notes(pad, (0..12).map(tune).collect());
        let files = Vec::new();
        let mut x = Loops { s, files };
        let end = x.track("End");
        x.s.notes(end.lane, vec![note(15, 1)]);
        x
    }

    fn mix(&mut self, c: MixerCmd) {
        self.s.run(Command::Mixer(c));
    }

    fn track(&mut self, name: &str) -> Track {
        let instrument = plugin("vizdaw.test.synth4", "Test Synth 4-Out");
        let (synth, _) = self.s.b.plugin_dest(name, instrument).unwrap();
        let strip = self.s.b.strip_of(StripKind::Instrument(synth)).unwrap();
        let lane = self.s.b.lane(self.s.seq, name, Some(synth)).unwrap();
        Track { lane, strip }
    }

    /// A looper on `strip` whose loops go to `outputs`: Loop 1 is three beats
    /// long and Loop 2 is two.
    fn looper(&mut self, strip: StripId, outputs: &[Option<Output>]) -> PluginInstanceId {
        let slot = self.s.b.insert(strip, looper_ref()).unwrap();
        for (loop_, (output, beats)) in (0u8..).zip(outputs.iter().zip([3, 2])) {
            let n = self.files.len() + 1;
            let frames = beats as usize * BEAT as usize;
            let sound: Vec<f32> = (0..frames).map(noise(n as u64)).collect();
            let name = format!("Loop {n}");
            self.s.run(Command::Looper(LooperCmd::AddLayer {
                slot,
                seq: self.s.seq,
                loop_,
                media: NewMedia {
                    path: format!("Media/{name}.caf"),
                    sample_rate: RATE,
                    channels: 2,
                    length_frames: frames as u64,
                    content_hash: self.hash(&sound),
                    name: name.clone(),
                },
                row: NewLoop {
                    unit: LoopUnit::Beats,
                    count: 0,
                    beats: Some(beats),
                    frames_exact: frames as f64,
                    rate: f64::from(RATE),
                    bpm: 120.0,
                    beats_per_bar: 4,
                    offset_beats: 0.0,
                    on: true,
                    speed: 1.0,
                    reversed: false,
                },
            }));
            self.files.push((name, sound));
            let change = LoopChange::Output(*output);
            self.s.run(Command::Looper(LooperCmd::Set {
                slot,
                loop_,
                change,
            }));
        }
        slot
    }

    /// The hash of the file that `saved` writes.
    fn hash(&self, sound: &[f32]) -> String {
        let dir = tempfile::tempdir().unwrap();
        let depth = self.s.b.doc().settings().format.depth;
        let (path, mode) = (dir.path().join("x.caf"), WriteMode::Normal);
        let mut w = CafWriter::create(&path, RATE, 2, depth, mode).unwrap();
        let both: Vec<f32> = sound.iter().flat_map(|x| [*x; 2]).collect();
        w.write(&both).unwrap();
        w.finish().unwrap().content_hash
    }

    /// A compressor on `on` that `from` presses down.
    fn duck(&mut self, on: StripId, from: StripId) -> PluginInstanceId {
        let slot = self.s.key(on, from, builtin_ref("compressor").unwrap());
        let params = [(1, -30.0), (2, 8.0), (4, 1.0), (5, 150.0)];
        let params = params.map(|(id, v)| (ParamId(id), v)).to_vec();
        self.mix(MixerCmd::SetPluginParams { slot, params });
        slot
    }

    fn saved(self) -> Disk {
        let files = self.files.iter();
        let files: Vec<_> = files.map(|(n, x)| (n.as_str(), x.as_slice())).collect();
        self.s.saved(&files)
    }
}

impl Disk {
    /// What the song sounds like.
    #[track_caller]
    fn sound(&self) -> Frames {
        let path = self.dir.path().join("mix.wav");
        let job = self.x.s.bounce(BounceRequestRow {
            depth: BitDepthRow::Float32,
            replace: true,
            ..mix(self.x.seq, self.dir.path())
        });
        let row = self.wait(job.unwrap());
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        assert_eq!(row.problems, Vec::<String>::new());
        read_wav(&path)
    }

    /// Bounces `lanes` in place, and returns the new tracks with what the job
    /// says.
    #[track_caller]
    fn in_place(&self, lanes: &[LaneId]) -> (Vec<u64>, Vec<String>) {
        let row = self.wait(self.start(lanes).unwrap());
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        assert_eq!(row.problems, Vec::<String>::new());
        let report = self.x.s.bounce_in_place_report(row.id).unwrap();
        (report.new_lanes, report.sentences)
    }

    /// The song sounds the same after a bounce of `lanes`, which are muted.
    #[track_caller]
    fn same_after(&self, lanes: &[LaneId], what: &str) -> Vec<String> {
        let before = self.sound();
        let (new, said) = self.in_place(lanes);
        assert_eq!(new.len(), lanes.len(), "{what}");
        let doc = self.song();
        let muted = |l: &LaneId| doc.lane(self.x.seq, *l).unwrap().mute;
        assert!(lanes.iter().all(muted), "{what}");
        near(&self.sound(), &before, what);
        said
    }

    fn song(&self) -> core_model::document::Document {
        core_model::file::from_json(&self.x.s.debug_document_json()).unwrap()
    }

    fn lane_names(&self) -> Vec<String> {
        let doc = self.song();
        let lanes = &doc.sequence(self.x.seq).unwrap().lanes;
        lanes.iter().map(|l| l.name.clone()).collect()
    }
}

/// The frames of a float WAV.
fn read_wav(p: &Path) -> Frames {
    let b = std::fs::read(p).unwrap();
    let mut at = 12;
    while at + 8 <= b.len() {
        let n = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
        if &b[at..at + 4] == b"data" {
            let f = |c: &[u8]| f32::from_le_bytes(c.try_into().unwrap());
            let frames = b[at + 8..at + 8 + n].chunks_exact(8);
            return frames.map(|c| [f(&c[..4]), f(&c[4..])]).collect();
        }
        at += 8 + n + (n & 1);
    }
    panic!("no data in {}", p.display());
}

fn loudest(x: &[[f32; 2]]) -> f32 {
    x.as_flattened().iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// How far the two are apart at most, to the end of the longer one: what
/// rings on after the song is in it, and a song that got longer.
fn apart(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    let (a, b) = (a.as_flattened(), b.as_flattened());
    let at = |x: &[f32], i: usize| x.get(i).copied().unwrap_or(0.0);
    let all = 0..a.len().max(b.len());
    all.fold(0.0, |m, i| m.max((at(a, i) - at(b, i)).abs()))
}

/// The same to within 1e-6: the channels are added in another order.
#[track_caller]
fn near(got: &[[f32; 2]], want: &[[f32; 2]], what: &str) {
    // Beat 14, where only loops play.
    let rest = &want[14 * BEAT as usize..15 * BEAT as usize];
    assert!(loudest(rest) > 0.05, "{what}: no loop is heard");
    let off = apart(got, want);
    assert!(off <= 1e-6, "{what}: {off:e} off");
}

const LEFT_OUT: &str = "The loops on Synth are left out. Use To Track in the looper.";

/// The looper's own channel, a bus and the main output.
fn outputs(x: &mut Loops) -> [Option<Output>; 3] {
    let bus = Output::Bus(x.s.b.bus("Echo").unwrap());
    [None, Some(bus), Some(Output::Master)]
}

#[test]
fn a_routed_loop_is_left_out() {
    let _g = serial();
    let made = |i: usize| {
        let mut x = Loops::new();
        let (pad, strip) = (x.s.pad, x.s.strip);
        let to = outputs(&mut x)[i];
        x.looper(strip, &[to, None]);
        let d = x.saved();
        assert_eq!(d.x.tracks(&[pad]).notes, [LEFT_OUT]);
        let file = d.made(d.start(&[pad]).unwrap()).remove(0);
        done(d.x);
        (file.tick, file.left)
    };
    let own = made(0);
    assert!(made(1) == own, "to a bus");
    assert!(made(2) == own, "to Master");
}

/// The loops play on from the old channel, each to where it went.
#[test]
fn the_song_sounds_the_same_with_loops_routed_away() {
    let _g = serial();
    for (one, two) in [(0, 0), (1, 0), (0, 2), (1, 2), (2, 2), (1, 1)] {
        let mut x = Loops::new();
        let (pad, strip) = (x.s.pad, x.s.strip);
        let to = outputs(&mut x);
        x.looper(strip, &[to[one], to[two]]);
        // What the loops with an output of their own do not go through.
        let gain_db = -7.0;
        x.mix(MixerCmd::SetGain { strip, gain_db });
        x.s.gain(strip, 0.5);
        let d = x.saved();
        d.same_after(&[pad], &format!("Loop 1 to {one}, Loop 2 to {two}"));
        done(d.x);
    }
}

/// A mute is free on a locked track, and a hidden one sounds.
#[test]
fn the_song_sounds_the_same_with_a_hidden_and_locked_track() {
    let _g = serial();
    let mut x = Loops::new();
    let (pad, strip) = (x.s.pad, x.s.strip);
    let to = outputs(&mut x);
    x.looper(strip, &[to[1], to[2]]);
    let d = x.saved();
    let (seq, lanes) = (d.x.seq.0, vec![pad.0]);
    let locked = LaneEdit::SetLocked {
        seq,
        lanes: lanes.clone(),
        locked: true,
    };
    let hidden = LaneEdit::SetHidden {
        seq,
        lanes,
        hidden: true,
    };
    for edit in [locked, hidden] {
        d.x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    }
    d.same_after(&[pad], "hidden and locked");
    done(d.x);
}

/// Nothing of it is in the new file, and the bus plays it as before.
#[test]
fn a_loop_of_another_track_in_the_tracks_bus() {
    let _g = serial();
    let mut x = Loops::new();
    let (pad, strip) = (x.s.pad, x.s.strip);
    let bus = x.s.b.bus("Group").unwrap();
    let output = Output::Bus(bus);
    x.mix(MixerCmd::SetOutput { strip, output });
    let other = x.track("Other");
    x.looper(other.strip, &[Some(output), None]);
    // What the two do to each other there.
    x.duck(bus, other.strip);
    let d = x.saved();
    assert_eq!(d.x.tracks(&[pad]).notes, Vec::<String>::new());
    d.same_after(&[pad], "a loop in the track's bus");
    done(d.x);
}

/// "Pad", ducked by the bus "Key", and a looper on "Kick" whose loops go to
/// `outputs`, where 1 is that bus.
fn keyed(outputs: [usize; 2], take_turns: bool) -> (Disk, [LaneId; 2], PluginInstanceId) {
    let mut x = Loops::new();
    let (pad, strip) = (x.s.pad, x.s.strip);
    let kick = x.track("Kick");
    x.s.notes(kick.lane, vec![note(2, 1)]);
    let key = x.s.b.bus("Key").unwrap();
    let to = [None, Some(Output::Bus(key)), Some(Output::Master)];
    let slot = x.looper(kick.strip, &outputs.map(|i| to[i]));
    x.s.run(Command::Looper(LooperCmd::SetOptions {
        slot,
        take_turns,
        stop_at: LoopStopAt::LoopEnd,
        with_song: true,
    }));
    x.duck(strip, key);
    (x.saved(), [pad, kick.lane], slot)
}

/// Loop 1 of another channel goes to the bus that keys the compressor of the
/// bounced one.
#[test]
fn a_key_bus_hears_a_routed_loop() {
    let _g = serial();
    let file = |outputs| {
        let (d, [pad, _], _) = keyed(outputs, false);
        let left = d.made(d.start(&[pad]).unwrap()).remove(0).left;
        done(d.x);
        left
    };
    let (with, without) = (file([1, 0]), file([0, 0]));
    let off = with.iter().zip(&without);
    let off = off.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(off > 0.05, "the loop does not duck the pad: {off}");
    for (outputs, take_turns) in [
        ([1, 0], false),
        ([1, 2], false),
        // Loop 2 is silent, also in a pass without Loop 1.
        ([0, 1], true),
        ([0, 1], false),
    ] {
        let (d, [pad, kick], _) = keyed(outputs, take_turns);
        // The kick alone, the pad alone, and both in one pass.
        for lanes in [vec![pad], vec![kick], vec![pad, kick]] {
            let what = format!("{outputs:?}, turns {take_turns}, {lanes:?}");
            d.same_after(&lanes, &what);
            d.x.s.undo().unwrap();
        }
        done(d.x);
    }
}

/// As with a send that changes: the file is not what the song plays now.
#[test]
fn an_output_changed_during_the_render() {
    let _g = serial();
    let (d, [pad, _], slot) = keyed([1, 0], false);
    let lanes = d.lane_names();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    let change = LoopChange::Output(Some(Output::Master));
    let away = LooperCmd::Set {
        slot,
        loop_: 0,
        change,
    };
    d.x.s.looper_edit(away).unwrap();
    d.x.s.debug_hold_jobs(false).unwrap();
    let row = d.wait(job);
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    let why = "Kick, which Pad listens to, changed while Pad was being bounced, \
               so nothing was added.";
    assert_eq!(row.message.as_deref(), Some(why));
    assert_eq!(d.lane_names(), lanes);
    done(d.x);
}

/// A plug-in that listens to the channel never hears the loops that go
/// elsewhere, so it can listen to the new one. With a loop that stays it is
/// named.
#[test]
fn a_plug_in_that_listens_to_the_bounced_channel() {
    let _g = serial();
    let listens = |one: usize, two: usize| {
        let mut x = Loops::new();
        let (pad, strip) = (x.s.pad, x.s.strip);
        let to = outputs(&mut x);
        x.looper(strip, &[to[one], to[two]]);
        let bass = x.track("Bass");
        x.s.notes(bass.lane, vec![note(1, 12)]);
        x.duck(bass.strip, strip);
        (x.saved(), pad)
    };
    let (d, pad) = listens(1, 2);
    let said = d.same_after(&[pad], "all loops away");
    assert!(!said.iter().any(|s| s.contains("listens")), "{said:?}");
    done(d.x);
    let (d, pad) = listens(1, 0);
    let (_, said) = d.in_place(&[pad]);
    let named = "Bass: Compressor still listens to Synth. Check its sidechain.";
    assert!(said.iter().any(|s| s == named), "{said:?}");
    done(d.x);
}

/// The tail of the bounce would make the song longer, and the loops play to
/// its end.
#[test]
fn a_tail_does_not_make_the_loops_play_longer() {
    let _g = serial();
    for case in [
        "routed",
        "on its channel",
        "on another track",
        "hidden and locked",
    ] {
        let mut x = Loops::new();
        let (pad, strip) = (x.s.pad, x.s.strip);
        let to = outputs(&mut x);
        x.s.notes(pad, vec![note(15, 1)]);
        let echo = plugin("vizdaw.test.echo", "Test Echo");
        let slot = x.s.b.insert(strip, echo).unwrap();
        let params = vec![(ParamId(GAIN), 1.0)];
        x.mix(MixerCmd::SetPluginParams { slot, params });
        let other = x.track("Other");
        match case {
            "routed" => x.looper(strip, &[to[1]]),
            "on its channel" => x.looper(strip, &[to[0]]),
            _ => x.looper(other.strip, &[to[0]]),
        };
        let d = x.saved();
        if case == "hidden and locked" {
            let (seq, lanes) = (d.x.seq.0, vec![other.lane.0]);
            let (hidden, locked) = (true, true);
            let hide = LaneEdit::SetHidden {
                seq,
                lanes: lanes.clone(),
                hidden,
            };
            for edit in [hide, LaneEdit::SetLocked { seq, lanes, locked }] {
                d.x.s.edit(EditCommand::Lane { edit }, None).unwrap();
            }
        }
        let end = |d: &Disk| seq_length(&d.song(), d.x.seq).unwrap();
        let (was, before) = (end(&d), d.sound());
        let (_, said) = d.in_place(&[pad]);
        assert_eq!(end(&d), was, "{case}");
        let cut = "Pad (bounced) ends where the song ended, so that the rest of the song plays as before.";
        assert!(said.iter().any(|s| s == cut), "{case}: {said:?}");
        // The cut region has a ramp at its end, as every region.
        let (after, song) = (d.sound(), SONG - EDGE as usize);
        let off = apart(&after[..song], &before[..song]);
        assert!(off <= 1e-6, "{case}: {off:e} off");
        let (now, was) = (&after[song..SONG], &before[song..SONG]);
        assert!(apart(now, was) < 0.3, "{case}: no more than the ramp");
        done(d.x);
    }
}

/// The new track has no loops, so it does not go to the bus of one: a solo of
/// that bus silences it.
#[test]
fn a_soloed_bus_that_only_a_loop_goes_to() {
    let _g = serial();
    type Edit = fn(&mut Loops, StripId);
    fn solo(x: &mut Loops, strip: StripId) {
        x.mix(MixerCmd::SetSolo { strip, solo: true });
    }
    fn draw(x: &mut Loops, strip: StripId, value: f64) {
        let pad = x.s.pad;
        let body = EventBody::automation(AutomationTarget::StripSolo(strip), value);
        x.s.notes(pad, vec![EventSpec::new(Tick(4 * Q), body)]);
    }
    /// Solos `strip` by a VCA of its own.
    fn vca(x: &mut Loops, strip: StripId) {
        let new = GroupCmd::NewVca {
            name: "Solos".into(),
            colour: Swatch::Purple,
            members: vec![strip],
        };
        x.s.run(Command::Groups(new));
        let vca = *x.s.b.doc().mixer().vcas().keys().next_back().unwrap();
        x.s.run(Command::Groups(GroupCmd::SetVcaSolo { vca, solo: true }));
    }
    let by_hand = "Echo is soloed. Pad (bounced) is silent until the solo is off, \
                   as only Loop 1 of Synth goes there.";
    let drawn = "Automation solos Echo. Pad (bounced) is silent while it does, \
                 as only Loop 1 of Synth goes there.";
    let cases: [(&str, Edit, Option<&str>); 9] = [
        ("by hand", solo, Some(by_hand)),
        ("drawn", |x, echo| draw(x, echo, 1.0), Some(drawn)),
        ("drawn and never on", |x, echo| draw(x, echo, 0.0), None),
        ("no solo", |_, _| {}, None),
        (
            "a send goes there too",
            |x, echo| {
                let (strip, send) = (x.s.strip, AuxSend::new(echo));
                x.mix(MixerCmd::AddSend { strip, send });
                solo(x, echo);
            },
            None,
        ),
        (
            "the track's channel is soloed too",
            |x, echo| {
                let strip = x.s.strip;
                solo(x, strip);
                solo(x, echo);
            },
            None,
        ),
        // A VCA's solo counts beside the channel's own, drawn or not.
        (
            "by a VCA, and drawn but never on",
            |x, echo| {
                draw(x, echo, 0.0);
                vca(x, echo);
            },
            Some(by_hand),
        ),
        (
            "by a VCA, and drawn",
            |x, echo| {
                draw(x, echo, 1.0);
                vca(x, echo);
            },
            Some(by_hand),
        ),
        (
            "the track's channel is soloed by a VCA, and drawn but never on",
            |x, echo| {
                let strip = x.s.strip;
                draw(x, strip, 0.0);
                vca(x, strip);
                solo(x, echo);
            },
            None,
        ),
    ];
    for (what, edit, want) in cases {
        let mut x = Loops::new();
        let (pad, strip) = (x.s.pad, x.s.strip);
        let to = outputs(&mut x);
        x.looper(strip, &[to[1], None]);
        let Some(Output::Bus(echo)) = to[1] else {
            panic!("no bus");
        };
        edit(&mut x, echo);
        let d = x.saved();
        let told = |all: &[String]| {
            let of = all.iter().find(|s| s.contains("solo"));
            of.cloned()
        };
        let want = want.map(String::from);
        assert_eq!(told(&d.x.tracks(&[pad]).notes), want, "{what}");
        let before = d.sound();
        let (_, said) = d.in_place(&[pad]);
        assert_eq!(told(&said), want, "{what}");
        let after = d.sound();
        if want.is_some() {
            assert!(apart(&after, &before) > 0.05, "{what}: it is silent");
        } else {
            near(&after, &before, what);
        }
        done(d.x);
    }
}

/// "Beats" plays a pattern through a gain, and the loops of its looper go to
/// a bus and to the main output.
struct Beats {
    d: Disk,
    lane: LaneId,
    region: EventId,
    gain: PluginInstanceId,
    slot: PluginInstanceId,
}

fn beats() -> Beats {
    let mut x = Loops::new();
    let to = outputs(&mut x);
    let beats = x.track("Beats");
    let hit = Step {
        velocity: 40_000,
        repeats: 1,
    };
    let row = StepRow {
        id: StepRowId(1),
        name: "Kick".into(),
        note: 60,
        dest: None,
        mute: false,
        size: StepSize::Sixteenth,
        hit_len: 50,
        steps: vec![hit; 3],
    };
    let body = EventBody::MidiRegion {
        length: Tick(4 * Q),
        name: Some("Beat".into()),
        loop_count: LoopCount::Count(2),
        fill_cap: None,
        pattern: Some(Arc::new(StepPattern {
            phase: Tick(0),
            swing: 50,
            rows: vec![row],
        })),
    };
    let region = x.s.b.event(x.s.seq, beats.lane, Q, body).unwrap();
    let gain = x.s.gain(beats.strip, 0.5);
    let slot = x.looper(beats.strip, &[to[1], to[2]]);
    Beats {
        d: x.saved(),
        lane: beats.lane,
        region,
        gain,
        slot,
    }
}

fn swing(s: &Session, region: EventId, swing: u8) {
    let region = region.0;
    let edit = PatternEdit::SetSwing { region, swing };
    s.edit(EditCommand::Pattern { edit }, None).unwrap();
}

/// A preset saved or loaded for what plays is no change of a track with
/// routed loops, and a pattern's swing is one.
#[test]
fn a_pattern_and_a_preset_beside_routed_loops() {
    let _g = serial();
    let support = tempfile::tempdir().unwrap();
    set_support_dir(support.path().to_string_lossy().into_owned()).unwrap();
    for (loads, changes) in [(false, false), (true, false), (false, true), (true, true)] {
        let what = format!("loads {loads}, changes {changes}");
        let b = beats();
        let (d, s) = (&b.d, &b.d.x.s);
        let save = |name: &str| {
            let work = s.preset_save(b.gain.0, name.into(), None).unwrap();
            s.preset_finish(work.run()).unwrap();
        };
        let name = format!("{loads} {changes}");
        save(&name);
        let (before, lanes) = (d.sound(), d.lane_names().len());
        s.debug_hold_jobs(true).unwrap();
        let job = d.start(&[b.lane]).unwrap();
        if loads {
            let from = Some(PresetFrom::Yours);
            let work = s.preset_load(b.gain.0, name, from, None).unwrap();
            s.preset_finish(work.run()).unwrap();
        } else {
            save(&format!("{name} again"));
        }
        if changes {
            swing(s, b.region, 70);
        }
        s.debug_hold_jobs(false).unwrap();
        let row = d.wait(job);
        if changes {
            assert_eq!(row.state, JobStateRow::Failed, "{what}: {row:?}");
            let why = "Beats changed while it was being bounced, so nothing was added.";
            assert_eq!(row.message.as_deref(), Some(why), "{what}");
            assert_eq!(d.lane_names().len(), lanes, "{what}");
        } else {
            assert_eq!(row.state, JobStateRow::Done, "{what}: {row:?}");
            assert_eq!(d.lane_names().len(), lanes + 1, "{what}");
            near(&d.sound(), &before, &what);
        }
        done(b.d.x);
    }
}

/// One song holds a pattern and loops with outputs of their own, and gets
/// both back after a crash, as they were last.
#[test]
fn a_pattern_and_routed_loops_come_back_after_a_crash() {
    let _g = serial();
    let b = beats();
    let (region, slot, lane) = (b.region, b.slot, b.lane);
    let seq = b.d.x.seq;
    // Loop 1's output, and the pattern's swing.
    let now = |doc: &core_model::document::Document| {
        let set = doc.plugin_slot(slot).unwrap().looper.clone().unwrap();
        let take = doc.lane(seq, lane).unwrap().active().unwrap().clone();
        let e = take.events.values().find(|e| e.id == region).unwrap();
        (set.loops[0].output, e.pattern().unwrap().swing)
    };
    let pj = || std::fs::read_to_string(b.d.pkg.join("project.json")).unwrap();
    assert!(pj().contains("\"version\": 20"));
    let saved = core_model::file::from_json(&pj()).unwrap();
    assert!(matches!(now(&saved), (Some(Output::Bus(_)), 50)));
    let change = LoopChange::Output(Some(Output::Master));
    let loop_ = 0;
    let set = LooperCmd::Set {
        slot,
        loop_,
        change,
    };
    b.d.x.s.looper_edit(set).unwrap();
    swing(&b.d.x.s, region, 70);
    let (sound, song) = (b.d.sound(), b.d.song());
    let last = (Some(Output::Master), 70);
    assert_eq!(now(&song), last);
    set_autosave_interval_ms(1);
    b.d.x.until("an autosave with both", || {
        let all = core_model::file::list_autosaves(&b.d.pkg).unwrap();
        let newest = all.first();
        let doc = newest.map(|a| core_model::file::load_autosave(&b.d.pkg, a).unwrap());
        doc.is_some_and(|d| now(&d) == last)
    });
    set_autosave_interval_ms(3_600_000);
    let Disk { x, pkg, dir } = b.d;
    simulate_crash(x.s);
    reset_host();
    let path = pkg.display().to_string();
    let autosave = recovery_check(path.clone()).unwrap().autosave;
    assert!(autosave.is_some());
    let options = OpenOptions {
        plugins_off: false,
        autosave,
    };
    let s = Session::open_with(path, options).unwrap();
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    let d = Disk {
        x: Open { s, seq },
        pkg,
        dir,
    };
    d.x.loaded();
    assert_eq!(now(&d.song()), last);
    assert_eq!(d.song().sequence(seq), song.sequence(seq));
    near(&d.sound(), &sound, "after the crash");
    done(d.x);
}
