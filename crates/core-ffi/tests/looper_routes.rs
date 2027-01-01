//! What a loop with an output of its own sounds like (loop outputs, Tasks 4
//! and 4b): in time, at its level, beside its channel, and under the
//! channel's mute.
//!
//! One test at a time, in a process of its own: the plug-in host is
//! process-wide.

mod common;
#[path = "common/loops.rs"]
mod loops;

use core_engine::bounce::{BounceSpec, StemPoint, song_start};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::TestInserts;
use core_model::automation::AutomationTarget;
use core_model::command::{Command, MixerCmd, SequenceCmd};
use core_model::event::EventBody;
use core_model::mixer::{GAIN_FLOOR_DB, Output, PluginRef, StripKind};
use core_model::sequence::LoopRange;
use core_model::time::Tick;
use loops::*;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use vizdaw_ffi::{
    BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSourceRow, ContainerRow, JobStateRow,
    Session,
};

/// One click at the start of each of two loops, Loop 1's on the left and
/// Loop 2's on the right: wherever Loop 1 goes, both land on the same frame,
/// and where they do when neither is routed.
#[test]
fn a_routed_loop_is_heard_in_time() {
    let _g = serial();
    for d in delays() {
        let song = |routed: bool| {
            let mut c = Channel::new(d, &silence());
            for (loop_, click) in [(0, [0.5, 0.0]), (1, [0.0, 0.5])] {
                let mut samples = vec![[0.0; 2]; 2 * BEAT];
                samples[0] = click;
                c.put(loop_, 2, &samples);
            }
            if routed {
                c.route(0, Some(Output::Bus(c.bus)));
            }
            c.done()
        };
        let clicks = |heard: &[[f32; 2]]| {
            [0, 1].map(|side| {
                let loud = |i: &usize| heard[*i][side].abs() > 1e-3;
                (0..heard.len()).filter(loud).collect::<Vec<_>>()
            })
        };
        let (channel, bus) = (song(false), song(true));
        // Nothing in it depends on the blocks.
        let want = clicks(&channel.play_for(&[1, 63, 257, 1024], FIVE));
        assert_eq!(want[0], [0, 2 * BEAT, 4 * BEAT], "{d:?}: not routed");
        assert_eq!(want[0], want[1], "{d:?}: not routed");
        for sizes in BLOCKS {
            let what = format!("{d:?} {sizes:?}");
            let heard = bus.play_for(sizes, FIVE);
            assert_eq!(clicks(&heard), want, "{what}");
            // Loop 1 went through the bus: its pan is one more centre.
            let centre = std::f32::consts::FRAC_1_SQRT_2;
            for (side, level) in [(0, 0.5 * centre * centre), (1, 0.5 * centre)] {
                for &i in &want[side] {
                    let off = (heard[i][side] - level).abs();
                    assert!(off < 1e-6, "{what}: {:?} at {i}", heard[i]);
                }
            }
        }
    }
}

/// A routed loop sounds as its file does on a track of its own that goes to
/// the same bus, at 0 dB and centred. Its channel plays beside it, with its
/// fader and its pan elsewhere.
#[test]
fn a_routed_loop_enters_as_a_centred_channel() {
    let _g = serial();
    let samples = sound(5, 8);
    for d in delays() {
        let song = |routed: bool| {
            let mut c = Channel::new(d, &keys());
            let (strip, bus) = (c.strip, c.bus);
            c.gain(strip, -9.0);
            c.b.mixer(MixerCmd::SetPan { strip, pan: 0.7 }).unwrap();
            if routed {
                c.put(0, 8, &samples);
                c.route(0, Some(Output::Bus(bus)));
            } else {
                c.track(&samples, bus);
            }
            c.done()
        };
        let (routed, track) = (song(true), song(false));
        let want = track.play_for(&[1, 63, 257, 1024], FIVE);
        for sizes in BLOCKS {
            let got = routed.play_for(sizes, FIVE);
            near(&got[FADE..], &want[FADE..], &format!("{d:?} {sizes:?}"));
        }
    }
}

/// The mix a session bounces: its first `frames`.
fn bounce(song: &Song, frames: usize) -> Vec<[f32; 2]> {
    core_model::file::save(&song.doc, &song.pkg).unwrap();
    let s = Session::open(song.pkg.display().to_string()).unwrap();
    let path = song.pkg.with_file_name("mix.wav");
    let id = s
        .bounce(BounceRequestRow {
            seq: song.seq.0,
            source: BounceSourceRow::Mix,
            range: BounceRangeRow::Song,
            container: ContainerRow::Wav,
            depth: BitDepthRow::Float32,
            rate: SR,
            dither: false,
            path: Some(path.display().to_string()),
            add_to_project: false,
            replace: true,
            loudness: None,
        })
        .unwrap();
    let until = Instant::now() + common::wait_limit();
    let job = loop {
        s.idle().unwrap();
        let job = s.job(id).unwrap();
        if job.state != JobStateRow::Running {
            break job;
        }
        assert!(Instant::now() < until, "the bounce does not end");
        std::thread::yield_now();
    };
    assert_eq!(job.state, JobStateRow::Done, "{job:?}");
    assert_eq!(job.problems, Vec::<String>::new());
    s.close().unwrap();
    let wav = std::fs::read(&path).unwrap();
    let mut at = 12;
    while &wav[at..at + 4] != b"data" {
        let n = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        at += 8 + n + (n & 1);
    }
    let f = |c: &[u8]| f32::from_le_bytes(c.try_into().unwrap());
    let all = wav[at + 8..].chunks_exact(8);
    all.take(frames).map(|c| [f(&c[..4]), f(&c[4..])]).collect()
}

/// A bounce of routed loops is Play from the start, to the last bit. The
/// plug-in that delays is the app's limiter: a session has no others.
#[test]
fn a_bounce_has_routed_loops_as_play_does() {
    let _g = serial();
    let limiter = core_host::builtin::builtin_ref("limiter").unwrap();
    for d in delays() {
        let song = |routed: bool| {
            let mut c = Channel::with(d, &limiter, &keys());
            c.put(0, 3, &sound(5, 3));
            c.put(1, 2, &sound(6, 2));
            if routed {
                c.route(0, Some(Output::Bus(c.bus)));
                c.route(1, Some(Output::Master));
            }
            c.gain(c.strip, GAIN_FLOOR_DB);
            c.done()
        };
        let routed = song(true);
        let got = bounce(&routed, FIVE);
        for (i, beat) in got.chunks(BEAT).enumerate() {
            assert!(loudest(beat) > 0.02, "{d:?}: beat {i} is silent");
        }
        // The fader is down, so all of it is what the outputs give.
        assert_eq!(loudest(&bounce(&song(false), FIVE)), 0.0, "{d:?}");
        for sizes in BLOCKS {
            let want = routed.play_for(sizes, FIVE);
            let first = (0..FIVE).find(|&i| got[i] != want[i]);
            assert_eq!((got.len(), first), (want.len(), None), "{d:?} {sizes:?}");
        }
    }
}

/// A looper on a bus: its loop goes to another bus, past the fader of the
/// first, and comes in time.
#[test]
fn a_looper_on_a_bus_routes_too() {
    let _g = serial();
    let samples = sound(5, 8);
    let late = || TestInserts::plugin("latency=480");
    let song = |routed: bool| {
        let mut c = Channel::new(NONE, &keys());
        let (slot, strip, echo) = (c.slot, c.strip, c.bus);
        c.output(strip, Output::Bus(echo));
        c.b.insert(echo, late()).unwrap();
        c.b.mixer(MixerCmd::MoveInsert {
            slot,
            strip: echo,
            index: 1,
        })
        .unwrap();
        c.b.insert(echo, late()).unwrap();
        c.gain(echo, GAIN_FLOOR_DB);
        let far = c.b.bus("Far").unwrap();
        c.b.insert(far, late()).unwrap();
        if routed {
            c.put(0, 8, &samples);
            c.route(0, Some(Output::Bus(far)));
        } else {
            c.track(&samples, far);
        }
        c.done()
    };
    let (routed, track) = (song(true), song(false));
    for sizes in BLOCKS {
        let (got, want) = (routed.play_for(sizes, FIVE), track.play_for(sizes, FIVE));
        near(&got[FADE..], &want[FADE..], &format!("{sizes:?}"));
    }
}

/// With its loops routed away, a channel is to the last bit what it is
/// without any.
#[test]
fn the_dry_sound_stays() {
    let _g = serial();
    let tone = |i: usize| (i as f32 * 0.057).sin() * 0.3;
    let tone: Vec<_> = (0..SONG).map(|i| [tone(i), tone(i + 11)]).collect();
    let all = Delays {
        before: true,
        after: true,
        on_bus: true,
    };
    for d in [NONE, all] {
        let song = |loops: bool, mute: bool| {
            let mut c = Channel::new(d, &tone);
            let (strip, bus) = (c.strip, c.bus);
            c.gain(strip, -4.5);
            c.b.mixer(MixerCmd::SetPan { strip, pan: -0.3 }).unwrap();
            if loops {
                c.put(0, 3, &sound(5, 3));
                c.put(1, 2, &sound(6, 2));
                c.route(0, Some(Output::Bus(bus)));
                c.route(1, Some(Output::Bus(bus)));
            }
            // What they are heard through.
            c.b.mixer(MixerCmd::SetMute { strip: bus, mute }).unwrap();
            c.done()
        };
        let (dry, away, heard) = (song(false, true), song(true, true), song(true, false));
        for sizes in BLOCKS {
            let bits = |s: &Song| {
                let heard = s.play_for(sizes, FIVE);
                assert!(loudest(&heard) > 0.05);
                hash(&heard)
            };
            let want = bits(&dry);
            assert_eq!(bits(&away), want, "{d:?} {sizes:?}");
            assert_ne!(bits(&heard), want, "{d:?} {sizes:?}: no loop plays");
        }
    }
}

/// The channel's fader does not touch a routed loop. Its mute silences it,
/// automated too, and it comes back at the level it had.
#[test]
fn a_channels_mute_silences_a_routed_loop() {
    let _g = serial();
    let song = |mute: bool, gain_db: f64| {
        let mut c = Channel::new(NONE, &silence());
        c.put(0, 8, &sound(5, 8));
        c.route(0, Some(Output::Bus(c.bus)));
        c.gain(c.strip, gain_db);
        let auto = c.b.lane(c.seq, "Auto", None).unwrap();
        for (tick, on) in [(0, false), (2 * Q, mute), (3 * Q, false)] {
            let on = if on { 1.0 } else { 0.0 };
            let body = EventBody::automation(AutomationTarget::StripMute(c.strip), on);
            c.b.event(c.seq, auto, tick, body).unwrap();
        }
        c.done().play_for(&[480], FIVE)
    };
    let open = song(false, 0.0);
    assert!(open.chunks(BEAT).all(|b| loudest(b) > 0.02));
    assert!(song(false, GAIN_FLOOR_DB) == open, "the fader");
    let muted = song(true, 0.0);
    // A mute falls on the start of a part of a block.
    let (off, on) = (2 * BEAT, 3 * BEAT);
    assert!(muted[..off - 480] == open[..off - 480], "before");
    assert_eq!(loudest(&muted[off + 480..on - 480]), 0.0, "muted");
    assert!(muted[on + 480..] == open[on + 480..], "after");
}

/// Where the looper, a plug-in that delays by 4800 frames (100 ms) and the
/// loop's output are. In each, the loop arrives at its output at another time
/// than the channel at its own.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Far {
    AfterTheLooper,
    OnTheLoopsBus,
    /// The channel goes to the bus that has the plug-in, the loop to Master.
    OnTheChannelsBus,
    /// The looper is on a synth's channel, and the plug-in on a bus that has
    /// no part in this.
    Elsewhere,
}

const FAR: [Far; 4] = [
    Far::AfterTheLooper,
    Far::OnTheLoopsBus,
    Far::OnTheChannelsBus,
    Far::Elsewhere,
];

/// What is drawn on at beat 2 and off at beat 3.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drawn {
    Mute,
    /// The solo of a bus that has no part in this.
    OtherSolo,
}

/// A song of which only a routed loop is heard, which is never at 0.
fn drawn(far: Far, drawn: Drawn) -> Song {
    drawn_with(far, drawn, TestInserts::plugin("latency=4800"))
}

/// The same with `late` as the plug-in that delays.
fn drawn_with(far: Far, drawn: Drawn, late: PluginRef) -> Song {
    let none = TestInserts::plugin("gain=1");
    let mut c = Channel::with(NONE, &none, &silence());
    let (slot, bus) = (c.slot, c.bus);
    let mut output = Output::Bus(bus);
    match far {
        Far::AfterTheLooper => drop(c.b.insert(c.strip, late).unwrap()),
        Far::OnTheLoopsBus => drop(c.b.insert(bus, late).unwrap()),
        Far::OnTheChannelsBus => {
            c.b.insert(bus, late).unwrap();
            c.output(c.strip, output);
            output = Output::Master;
        }
        Far::Elsewhere => {
            c.b.dest("Synth", "builtin:synth", 0).unwrap();
            c.strip = c.b.strip_of(StripKind::BuiltinSynth).unwrap();
            let (strip, index) = (c.strip, 0);
            c.b.mixer(MixerCmd::MoveInsert { slot, strip, index })
                .unwrap();
            let other = c.b.bus("Elsewhere").unwrap();
            c.b.insert(other, late).unwrap();
        }
    }
    c.put(0, 2, &vec![[0.3, -0.15]; 2 * BEAT]);
    c.route(0, Some(output));
    let target = match drawn {
        Drawn::Mute => AutomationTarget::StripMute(c.strip),
        Drawn::OtherSolo => AutomationTarget::StripSolo(c.b.bus("Other").unwrap()),
    };
    let auto = c.b.lane(c.seq, "Auto", None).unwrap();
    for (tick, on) in [(0, 0.0), (2 * Q, 1.0), (3 * Q, 0.0)] {
        let body = EventBody::automation(target, on);
        c.b.event(c.seq, auto, tick, body).unwrap();
    }
    c.done()
}

/// What a bounce in blocks of `block` gives: its first `frames`. By the
/// engine's own bounce, as the app's session has no such plug-in.
fn engine_bounce(song: &Song, block: u32, frames: usize) -> Vec<[f32; 2]> {
    let mut stage = song.ready(block);
    let start = song_start(song.doc.sequence(song.seq).unwrap(), f64::from(SR));
    stage.stores.iter().for_each(|(_, s)| s.play_from(start));
    let spec = BounceSpec {
        mix: true,
        stems: Vec::new(),
        stem_point: StemPoint::Post,
        heard_stems: Vec::new(),
        start: Tick(0),
        end: Tick(frames as i64 * Q / BEAT as i64),
        tail_cap: 0,
        to_cap: false,
    };
    let mut heard = Vec::new();
    core_engine::bounce::bounce(
        &mut stage.engine,
        &mut stage.out,
        &spec,
        block,
        &mut |_, l, r| {
            heard.extend(l.iter().zip(r).map(|(l, r)| [*l, *r]));
            Ok(())
        },
        &mut |_| (),
        &AtomicBool::new(false),
    )
    .unwrap();
    heard.truncate(frames);
    heard
}

/// The loop is silent from beat 2 to beat 3, to the frame, and nowhere else.
#[track_caller]
fn silent_for_a_beat(heard: &[[f32; 2]], what: &str) {
    assert_eq!(heard.len(), 4 * BEAT, "{what}");
    let (first, last) = (2 * BEAT, 3 * BEAT);
    let silent: Vec<_> = (0..heard.len()).filter(|i| heard[*i] == [0.0; 2]).collect();
    let ends = (silent.first().copied(), silent.last().map(|i| i + 1));
    assert_eq!(ends, (Some(first), Some(last)), "{what}");
    assert_eq!(silent.len(), BEAT, "{what}");
}

fn lands(what: Drawn) {
    let _g = serial();
    for far in FAR {
        let song = drawn(far, what);
        for sizes in [&[64][..], &[480], &[1024]] {
            let heard = song.play_for(sizes, 4 * BEAT);
            silent_for_a_beat(&heard, &format!("{what:?}, {far:?}, {sizes:?}"));
        }
        let heard = engine_bounce(&song, 512, 4 * BEAT);
        silent_for_a_beat(&heard, &format!("{what:?}, {far:?}, a bounce"));
    }
}

/// A mute that is drawn on a channel acts on its routed loop where it is
/// drawn, whatever delays the channel and the loop on their ways.
#[test]
fn a_drawn_mute_reaches_a_routed_loop_on_time() {
    lands(Drawn::Mute);
}

/// So does another channel's solo, and the loop is back when that ends.
#[test]
fn a_drawn_solo_reaches_a_routed_loop_on_time() {
    lands(Drawn::OtherSolo);
}

/// The song goes round, and the seam lies inside the mute: the loop is silent
/// at the song's own places, to the frame, before the seam and after it.
#[test]
fn a_drawn_mute_holds_over_the_seam_of_a_cycle() {
    let _g = serial();
    // Beats 2 to 3 are mute. Once the song jumps back out of that, and once
    // into it.
    for (from, to) in [(1.0, 2.5), (2.5, 3.5)] {
        for far in FAR {
            let mut song = drawn(far, Drawn::Mute);
            let tick = |beat: f64| Tick((beat * Q as f64) as i64);
            let mut b = Builder::from_doc(song.doc.clone());
            b.run(Command::Sequence(SequenceCmd::SetLoopRange {
                seq: song.seq,
                range: Some(LoopRange {
                    start: tick(from),
                    end: tick(to),
                }),
            }))
            .unwrap();
            song.doc = b.finish();
            let [from, to] = [from, to].map(|beat| (beat * BEAT as f64) as usize);
            for sizes in [&[64][..], &[480], &[1024]] {
                let mut stage = song.ready(sizes[0]);
                stage.engine.set_loop(true).unwrap();
                stage.engine.play().unwrap();
                let late = stage.engine.latency_frames() as usize;
                let frames = to + 2 * (to - from);
                stage.play(&mut sizes.iter().cycle(), late + frames);
                let heard = &stage.heard[late..late + frames];
                let wrong = (0..frames).find(|&i| {
                    let at = if i < to {
                        i
                    } else {
                        from + (i - to) % (to - from)
                    };
                    let mute = (2 * BEAT..3 * BEAT).contains(&at);
                    (heard[i] == [0.0; 2]) != mute
                });
                assert_eq!(wrong, None, "{far:?}, {from} to {to}, {sizes:?}");
            }
        }
    }
}

/// The same mute in a bounce of a session, whose plug-in that delays is the
/// app's limiter: to the frame, and as Play has it.
#[test]
fn a_sessions_bounce_has_a_drawn_mute_on_time() {
    let _g = serial();
    for far in FAR {
        let limiter = core_host::builtin::builtin_ref("limiter").unwrap();
        let song = drawn_with(far, Drawn::Mute, limiter);
        let got = bounce(&song, 4 * BEAT);
        silent_for_a_beat(&got, &format!("{far:?}"));
        assert!(got == song.play_for(&[480], 4 * BEAT), "{far:?}: as Play");
    }
}
