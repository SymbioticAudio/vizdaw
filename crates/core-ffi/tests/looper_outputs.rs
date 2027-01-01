//! An output for each loop: what must not change (loop outputs, Task 2), and
//! that a change of it while the song plays does not click (Task 5). What a
//! routed loop sounds like is in `looper_routes.rs`.
//!
//! The first song has loops on their own channel only. What the main output
//! gives, to the last bit, was written down from the engine as it was before
//! loops had outputs, on Linux and on macOS.
//!
//! One test at a time, in a process of its own: the plug-in host is
//! process-wide.

mod common;
#[path = "common/loops.rs"]
mod loops;

use core_dsp::looper::{CHUNK_FRAMES, LoopId, LoopSource, LoopState, Press};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::TestInserts;
use core_host::builtin::looper::{StoreEvent, looper_ref};
use core_model::automation::AutomationTarget;
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::command::{Command, MixerCmd};
use core_model::document::Document;
use core_model::event::EventBody;
use core_model::ids::StripId;
use core_model::looper::{LoopUnit, loop_sets};
use core_model::mixer::{AuxSend, Output};
use loops::*;
use std::sync::Arc;

/// Where a plug-in is that delays by 480 frames.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Late {
    Nowhere,
    BeforeTheLooper,
    AfterIt,
    OnTheBus,
}

const PLACES: [Late; 4] = [
    Late::Nowhere,
    Late::BeforeTheLooper,
    Late::AfterIt,
    Late::OnTheBus,
];

/// A track with a file, a looper with two uneven loops, one reversed and one
/// at half speed, two later effects, a send, and a mute that is automated.
/// The send feeds a bus with a looper of its own.
fn song(late: Late) -> Song {
    let (mut b, seq, strip, pkg, dir) = one_track(&keys());
    let delay = |b: &mut Builder, on: StripId, here: Late| {
        if here == late {
            let plugin = TestInserts::plugin("latency=480");
            b.insert(on, plugin).unwrap();
        }
    };

    delay(&mut b, strip, Late::BeforeTheLooper);
    let slot = b.insert(strip, looper_ref()).unwrap();
    delay(&mut b, strip, Late::AfterIt);
    for effect in ["gain=0.7", "gain=1.3"] {
        b.insert(strip, TestInserts::plugin(effect)).unwrap();
    }
    layer(&mut b, &pkg, (slot, seq), 0, (Some(3), 1.0), 72_000.0);
    layer(&mut b, &pkg, (slot, seq), 1, (None, 0.377), 17_771.0);
    for (loop_, change) in [
        (0, LoopChange::Reverse(true)),
        (0, LoopChange::Level(-3.5)),
        (1, LoopChange::Half(true)),
    ] {
        b.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_,
            change,
        }))
        .unwrap();
    }

    let bus = b.bus("Echo").unwrap();
    let mut send = AuxSend::new(bus);
    send.level_db = -6.0;
    b.mixer(MixerCmd::AddSend { strip, send }).unwrap();
    let on_bus = b.insert(bus, looper_ref()).unwrap();
    delay(&mut b, bus, Late::OnTheBus);
    b.insert(bus, TestInserts::plugin("gain=0.9")).unwrap();
    layer(&mut b, &pkg, (on_bus, seq), 0, (Some(5), 0.0), 120_000.0);

    // Off a block's edge, and off a beat.
    let auto = b.lane(seq, "Auto", None).unwrap();
    for (tick, mute) in [(0, 0.0), (6 * Q + 101, 1.0), (7 * Q + 37, 0.0)] {
        let body = EventBody::automation(AutomationTarget::StripMute(strip), mute);
        b.event(seq, auto, tick, body).unwrap();
    }
    assert_eq!(b.doc().mixer().strip(bus).unwrap().output, Output::Master);
    Song {
        doc: b.finish(),
        seq,
        pkg,
        _dir: dir,
    }
}

/// By place of the delay ([`PLACES`]), then by blocks ([`BLOCKS`]). Blocks of
/// 64 give others: the mute falls on the start of a part of a block, which is
/// up to 32 frames away.
type Hashes = [[u64; 4]; 4];

const LINUX: Hashes = [
    [
        0xf459_da6c_d674_f415,
        0x47ee_fbd9_f231_adba,
        0x47ee_fbd9_f231_adba,
        0x47ee_fbd9_f231_adba,
    ],
    [
        0xe3dd_c020_9fc1_263b,
        0xbe0a_8fc0_df24_b910,
        0xbe0a_8fc0_df24_b910,
        0xbe0a_8fc0_df24_b910,
    ],
    [
        0x57aa_2008_1709_2e9b,
        0x173f_770b_7f9d_81f9,
        0x173f_770b_7f9d_81f9,
        0x173f_770b_7f9d_81f9,
    ],
    [
        0xe8a6_5ebc_5381_94ff,
        0x4c09_a80c_8a57_39ee,
        0x4c09_a80c_8a57_39ee,
        0x4c09_a80c_8a57_39ee,
    ],
];
/// Taken on its own machine; it came out the same.
const MACOS: Hashes = LINUX;

/// A song whose loops are all on "This channel" sounds as it did before
/// there was another output, to the last bit.
#[test]
fn loops_on_their_channel_render_as_before() {
    let _g = serial();
    let want = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        LINUX
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        MACOS
    } else {
        eprintln!("skipped: nothing is written down for this system");
        return;
    };
    // The loops are heard, and the mute is.
    let (all, dry) = (
        song(Late::Nowhere).play(&[480]),
        song(Late::Nowhere).without_loops().play(&[480]),
    );
    for beat in 0..HEARD / BEAT {
        let at = beat * BEAT..(beat + 1) * BEAT;
        let off = all[at.clone()].iter().zip(&dry[at]);
        let most = off.map(|(a, d)| (a[0] - d[0]).abs()).fold(0.0, f32::max);
        assert!(most > 0.01, "no loop in beat {beat}");
    }
    let muted = 6 * BEAT + BEAT / 2..7 * BEAT;
    assert_eq!(loudest(&dry[muted]), 0.0, "the mute");
    assert!(loudest(&dry[8 * BEAT..]) > 0.05, "after the mute");

    let got = PLACES.map(|late| {
        let song = song(late);
        BLOCKS.map(|sizes| hash(&song.play(sizes)))
    });
    let show = |h: Hashes| {
        h.map(|r| r.map(|x| format!("{x:#018x}")).join(", "))
            .join("\n")
    };
    assert_eq!(show(got), show(want), "got (left), written down (right)");
}

// ---- A loop with an output of its own ----

/// Changing nothing but an output starts, stops and loads nothing: the store
/// asks for no audio and gives the looper no message, and the loop goes on
/// where it is. To Master it even sounds the same, but for the dip.
#[test]
fn changing_only_the_output_leaves_playback_alone() {
    let _g = serial();
    let song = {
        let mut c = Channel::new(NONE, &keys());
        c.put(0, 3, &sound(5, 3));
        c.put(1, 2, &sound(6, 2));
        c.done()
    };
    let slot = loop_sets(&song.doc).next().unwrap().0;
    let doc = |output| {
        let mut b = Builder::from_doc(song.doc.clone());
        let change = LoopChange::Output(output);
        b.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_: 0,
            change,
        }))
        .unwrap();
        b.finish()
    };
    let want = song.play_for(&[480], FIVE);

    let mut stage = song.stage(480);
    let store = Arc::clone(&stage.stores[0].1);
    let mut sizes = [480].iter().cycle();
    // Twice: `is_behind` is true if the first gave the looper a message for
    // the loop's layers that is still on its way.
    let show = |set: &core_model::looper::LoopSet| {
        for _ in 0..2 {
            store.show(set, &|m| panic!("it asks for {m:?}"));
        }
        [LoopId::One, LoopId::Two].map(|l| store.is_behind(l))
    };
    drop(store.events());
    let mut want = want;
    for (from, output) in [(BEAT, Some(Output::Master)), (3 * BEAT, None)] {
        let (at, taken) = whole_tick(&[480], from);
        stage.play(&mut sizes, at);
        assert_eq!(stage.heard.len(), at);
        let doc = doc(output);
        stage.engine.load(&doc, song.seq).unwrap();
        let before = store.view();
        let (_, set) = loop_sets(&doc).next().unwrap();
        assert_eq!(set.loops[0].output, output);
        assert_eq!(show(set), [false; 2], "{output:?}");
        stage.play(&mut sizes, at + 10 * 480);
        let after = store.view();
        for (a, b) in before.loops.iter().zip(&after.loops) {
            assert_eq!((a.state, a.on, a.layers), (b.state, b.on, b.layers));
        }
        assert_eq!(after.loading, [false; 2]);
        assert_eq!(store.events().len(), 0, "{output:?}");
        // Out, and in again once the output is changed.
        let dip = at..taken + FADE;
        want[dip.clone()].copy_from_slice(&stage.heard[dip]);
    }
    stage.play(&mut sizes, FIVE);
    near(&stage.heard[..FIVE], &want, "to Master and back");

    // The check above can fail: an edit that changes the layers is seen.
    let mut b = Builder::from_doc(song.doc.clone());
    b.run(Command::Looper(LooperCmd::Clear {
        slot,
        loops: [true, false],
    }))
    .unwrap();
    let doc = b.finish();
    let (_, set) = loop_sets(&doc).next().unwrap();
    assert_eq!(show(set), [true, false]);
}

// ---- An output that changes while the song plays ----

/// `beats` beats of a tone of 100 Hz at 0.5, from its top on. Its largest
/// step is 0.0066.
fn tone(beats: usize) -> impl Iterator<Item = f32> {
    let turn = std::f64::consts::TAU / 480.0;
    (0..beats * BEAT).map(move |i| (0.5 * (i as f64 * turn).cos()) as f32)
}

/// The tone's own largest step, the fade's, and a little.
const SMOOTH: f32 = 0.012;

/// `doc` with `loop_` of its first looper going to `output`.
fn sent(doc: &Document, loop_: u8, output: Option<Output>) -> Document {
    let slot = loop_sets(doc).next().unwrap().0;
    let change = LoopChange::Output(output);
    let mut b = Builder::from_doc(doc.clone());
    b.run(Command::Looper(LooperCmd::Set {
        slot,
        loop_,
        change,
    }))
    .unwrap();
    b.finish()
}

/// The song after another edit: the files are the same.
fn with_doc(song: &Song, doc: Document) -> Song {
    Song {
        doc,
        seq: song.seq,
        pkg: song.pkg.clone(),
        _dir: tempfile::tempdir().unwrap(),
    }
}

/// The end of a block of `sizes`, from `from` on, and the end of the first
/// one that is [`FADE`] later, where that is at a whole tick: a song that is
/// loaded anywhere else can move by a frame, with or without a looper.
fn whole_tick(sizes: &[u32], from: usize) -> (usize, usize) {
    let mut at = 0;
    let blocks = sizes.iter().cycle().map(|n| {
        at += *n as usize;
        at
    });
    let ends: Vec<_> = blocks.take_while(|at| *at < HEARD).collect();
    let taken = |at| *ends.iter().find(|end| **end >= at + FADE).unwrap();
    let whole = |at: &&usize| **at >= from && taken(**at) % 25 == 0;
    let at = *ends.iter().find(whole).unwrap();
    (at, taken(at))
}

/// What is heard of a song of which an edit is made while it plays.
struct Change {
    heard: Vec<[f32; 2]>,
    /// The frame at which the song was loaded again.
    at: usize,
    /// The first frame of the block that took the new graph.
    taken: usize,
}

impl Change {
    /// Plays `song`, which becomes `to` after two beats.
    fn play(song: &Song, to: &Document, sizes: &[u32], frames: usize) -> Change {
        let (at, _) = whole_tick(sizes, 2 * BEAT);
        let mut stage = song.stage(*sizes.iter().max().unwrap());
        let mut sizes = sizes.iter().cycle();
        stage.play(&mut sizes, at);
        assert_eq!(stage.heard.len(), at);
        let report = stage.engine.load(to, song.seq).unwrap();
        assert_eq!(report.graph.error, None);
        let graphs = stage.engine.graphs_applied();
        let mut taken = at;
        loop {
            stage.play(&mut sizes, taken + 1);
            if stage.engine.graphs_applied() > graphs {
                break;
            }
            taken = stage.heard.len();
        }
        stage.play(&mut sizes, frames);
        stage.heard.truncate(frames);
        Change {
            heard: stage.heard,
            at,
            taken,
        }
    }
}

/// The largest step between two samples of a side.
fn largest_step(heard: &[[f32; 2]]) -> f32 {
    let steps = heard.windows(2).flat_map(|w| {
        let [a, b] = [w[0], w[1]];
        [(b[0] - a[0]).abs(), (b[1] - a[1]).abs()]
    });
    steps.fold(0.0, f32::max)
}

/// No sample is off by more than 1e-6.
#[track_caller]
fn same(got: &[[f32; 2]], want: &[[f32; 2]], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    let near = |a: f32, b: f32| (a - b).abs() <= 1e-6;
    let off = |i: &usize| (0..2).any(|k| !near(got[*i][k], want[*i][k]));
    let first = (0..got.len()).find(off);
    let both = first.map(|i| (got[i], want[i]));
    assert_eq!(first, None, "{what}: {both:?}");
}

/// One looper with a loop of a tone, and its ways out: its channel, two
/// buses, Master.
fn tone_song(d: Delays) -> (Song, [Option<Output>; 4]) {
    let mut c = Channel::new(d, &silence());
    let samples: Vec<_> = tone(2).map(|x| [x, -0.5 * x]).collect();
    c.put(0, 2, &samples);
    let far = c.b.bus("Far").unwrap();
    let ways = [
        None,
        Some(Output::Bus(c.bus)),
        Some(Output::Bus(far)),
        Some(Output::Master),
    ];
    (c.done(), ways)
}

/// From the channel to a bus, from there to another, to Master, and from a
/// bus to the channel; and the Undo of each.
const CHANGES: [(usize, usize); 6] = [(0, 1), (1, 0), (1, 2), (2, 1), (1, 3), (3, 1)];

#[test]
fn a_changed_output_does_not_click() {
    let _g = serial();
    let (song, ways) = tone_song(NONE);
    for (from, to) in CHANGES {
        let (from_doc, to_doc) = (sent(&song.doc, 0, ways[from]), sent(&song.doc, 0, ways[to]));
        let first = with_doc(&song, from_doc);
        for sizes in BLOCKS {
            let what = format!("{from} to {to}, {sizes:?}");
            let change = Change::play(&first, &to_doc, sizes, 4 * BEAT);
            let most = largest_step(&change.heard);
            assert!(most <= SMOOTH, "{what}: a step of {most}");
        }
    }
}

#[test]
fn the_dip_is_short_and_the_loop_stays_in_time() {
    let _g = serial();
    let (song, ways) = tone_song(NONE);
    for (from, to) in CHANGES {
        let [from_song, to_song] = [from, to].map(|k| with_doc(&song, sent(&song.doc, 0, ways[k])));
        for sizes in BLOCKS {
            let what = format!("{from} to {to}, {sizes:?}");
            let change = Change::play(&from_song, &to_song.doc, sizes, 4 * BEAT);
            let Change { heard, at, taken } = &change;
            assert_eq!((*at, *taken), whole_tick(sizes, 2 * BEAT), "{what}");
            let [before, after] = [&from_song, &to_song].map(|s| s.play_for(sizes, 4 * BEAT));
            assert!(loudest(&after[*taken..]) > 0.1, "{what}");
            same(&heard[..*at], &before[..*at], &what);
            // Faded out, and silent until the change.
            assert_eq!(loudest(&heard[at + FADE..*taken]), 0.0, "{what}");
            same(&heard[taken + FADE..], &after[taken + FADE..], &what);
        }
    }
}

/// Loop 1 is on the left and changes; Loop 2 and the track are on the right.
#[test]
fn the_other_loop_and_the_live_sound_do_not_dip() {
    let _g = serial();
    let track: Vec<_> = keys().iter().map(|k| [0.0, k[0]]).collect();
    let mut c = Channel::new(NONE, &track);
    let left: Vec<_> = tone(2).map(|x| [x, 0.0]).collect();
    let right: Vec<_> = sound(5, 2).iter().map(|s| [0.0, s[0]]).collect();
    c.put(0, 2, &left);
    c.put(1, 2, &right);
    let bus = Some(Output::Bus(c.bus));
    let song = c.done();
    for other in [None, bus] {
        let song = with_doc(&song, sent(&song.doc, 1, other));
        for sizes in BLOCKS {
            let what = format!("Loop 2 to {other:?}, {sizes:?}");
            let change = Change::play(&song, &sent(&song.doc, 0, bus), sizes, 4 * BEAT);
            let want = song.play_for(sizes, 4 * BEAT);
            let side = |heard: &[[f32; 2]], k: usize| -> Vec<[f32; 2]> {
                heard.iter().map(|s| [s[k]; 2]).collect()
            };
            near(&side(&change.heard, 1), &side(&want, 1), &what);
            let dip = change.at + FADE..change.taken + 1;
            assert!(loudest(&side(&change.heard, 0)[dip]) < 0.01, "{what}");
        }
    }
}

/// Loop 2 is stopped, and is started again while Loop 1 fades out: nothing
/// waits for it, but it must not jump from one output to the other.
#[test]
fn a_loop_that_starts_while_another_fades_does_not_click() {
    let _g = serial();
    let mut c = Channel::new(NONE, &silence());
    let sides: [Vec<_>; 2] = [
        tone(2).map(|x| [x, 0.0]).collect(),
        tone(2).map(|x| [0.0, x]).collect(),
    ];
    c.put(0, 2, &sides[0]);
    c.put(1, 2, &sides[1]);
    let bus = Some(Output::Bus(c.bus));
    let song = c.done();
    let routed = sent(&sent(&song.doc, 0, bus), 1, bus);
    for (from, to) in [(&song.doc, &routed), (&routed, &song.doc)] {
        let first = with_doc(&song, from.clone());
        let mut stage = first.stage(64);
        let store = Arc::clone(&stage.stores[0].1);
        let mut sizes = [64].iter().cycle();
        stage.play(&mut sizes, BEAT);
        assert!(store.press(Press::StopLoop(LoopId::Two), 0));
        let (at, taken) = whole_tick(&[64], 2 * BEAT);
        stage.play(&mut sizes, at);
        assert_eq!(store.view().loops[1].state, LoopState::Stopped);
        assert!(loudest(&stage.heard[at - 480..]) > 0.2, "Loop 1 plays");
        stage.engine.load(to, song.seq).unwrap();
        stage.play(&mut sizes, at + 64);
        assert!(store.press(Press::Loop(LoopId::Two), 0));
        stage.play(&mut sizes, taken);
        assert_eq!(store.view().loops[1].state, LoopState::Playing);
        let right: Vec<_> = stage.heard[at..].iter().map(|s| [0.0, s[1]]).collect();
        assert_eq!(loudest(&right), 0.0, "before the change");
        stage.play(&mut sizes, 3 * BEAT);
        let right: Vec<_> = stage.heard[at..].iter().map(|s| [0.0, s[1]]).collect();
        assert!(loudest(&right) > 0.2, "it comes in");
        let most = largest_step(&stage.heard[at..]);
        assert!(most <= SMOOTH, "a step of {most}");
    }
}

/// The output changes while the looper is bypassed, which nothing waits for,
/// and the bypass goes off in the same load, in the next one, or a block
/// later. The loop comes in through the new output without a step.
#[test]
fn a_change_while_bypassed_does_not_click_when_the_looper_comes_back() {
    let _g = serial();
    let (song, ways) = tone_song(NONE);
    let slot = loop_sets(&song.doc).next().unwrap().0;
    let bypassed = |doc: &Document| {
        let mut b = Builder::from_doc(doc.clone());
        b.mixer(MixerCmd::SetBypass { slot, bypass: true }).unwrap();
        b.finish()
    };
    for (from, to) in [(0, 1), (1, 0), (1, 3)] {
        let [from, to] = [from, to].map(|k| sent(&song.doc, 0, ways[k]));
        let want = with_doc(&song, to.clone()).play_for(&[64], 3 * BEAT);
        let first = with_doc(&song, from.clone());
        let (from_off, to_off) = (bypassed(&from), bypassed(&to));
        // Bypassed for one block only, and for many.
        for blocks in [1, 100] {
            for (what, loads) in [
                ("one load", vec![vec![&to]]),
                ("two loads", vec![vec![&to_off, &to]]),
                ("a block later", vec![vec![&to_off], vec![&to]]),
            ] {
                let mut stage = first.stage(64);
                let mut sizes = [64].iter().cycle();
                let back = 2 * BEAT - 2 * BEAT % 64;
                stage.play(&mut sizes, back - 64 * blocks);
                stage.engine.load(&from_off, song.seq).unwrap();
                stage.play(&mut sizes, back);
                assert_eq!(loudest(&stage.heard[back - 64..]), 0.0, "{what}");
                let graphs = stage.engine.graphs_applied();
                let count: usize = loads.iter().map(Vec::len).sum();
                for (k, docs) in loads.iter().enumerate() {
                    for doc in docs {
                        stage.engine.load(doc, song.seq).unwrap();
                    }
                    stage.play(&mut sizes, back + 64 * (k + 1));
                }
                let taken = stage.engine.graphs_applied() - graphs;
                assert_eq!(taken, count as u64, "{what}: nothing waits");
                stage.play(&mut sizes, 3 * BEAT);
                let most = largest_step(&stage.heard[back - 64..]);
                assert!(most <= SMOOTH, "{what}, {blocks}: a step of {most}");
                // Loads between whole ticks may move it by a frame.
                let at = back + 64 * loads.len() + FADE;
                let (got, want) = (loudest(&stage.heard[at..]), loudest(&want[at..]));
                assert!((got - want).abs() < 1e-3, "{what}: {got}, not {want}");
            }
        }
    }
}

/// What the old bus still has to say is heard after the change.
#[test]
fn an_echo_on_the_old_bus_rings_out() {
    let _g = serial();
    let mut c = Channel::new(NONE, &silence());
    let echo = core_host::builtin::builtin_ref("delay").unwrap();
    c.b.insert(c.bus, echo).unwrap();
    let samples: Vec<_> = tone(2).map(|x| [x, x]).collect();
    c.put(0, 2, &samples);
    c.route(0, Some(Output::Bus(c.bus)));
    let song = c.done();
    let master = with_doc(&song, sent(&song.doc, 0, Some(Output::Master)));
    for sizes in BLOCKS {
        let change = Change::play(&song, &master.doc, sizes, FIVE);
        // All but the loop on Master is the echo.
        let alone = master.play_for(sizes, FIVE);
        let from = change.taken + FADE;
        let all = change.heard[from..].iter().zip(&alone[from..]);
        let tail: Vec<_> = all.map(|(a, b)| [a[0] - b[0], a[1] - b[1]]).collect();
        assert!(loudest(&tail[..BEAT / 2]) > 0.02, "{sizes:?}: no echo");
        assert!(largest_step(&change.heard[change.at..]) <= SMOOTH * 2.0);
    }
}

/// Loop 1 records what the track plays while the output of Loop 2 changes.
#[test]
fn a_recording_goes_on_through_a_change() {
    let _g = serial();
    let track = keys();
    let mut c = Channel::new(NONE, &track);
    c.put(1, 2, &sound(6, 2));
    let length = LoopChange::Length {
        unit: LoopUnit::Free,
        count: 0,
    };
    let slot = c.slot;
    c.b.run(Command::Looper(LooperCmd::Set {
        slot,
        loop_: 0,
        change: length,
    }))
    .unwrap();
    let bus = Some(Output::Bus(c.bus));
    let song = c.done();
    let routed = sent(&song.doc, 1, bus);
    for sizes in BLOCKS {
        let (at, _) = whole_tick(sizes, 2 * BEAT);
        // The layer, and the song's frame at which it begins.
        let layer = |to: Option<&Document>| {
            let mut stage = song.stage(*sizes.iter().max().unwrap());
            let store = Arc::clone(&stage.stores[0].1);
            let mut sizes = sizes.iter().cycle();
            let press = || store.press_for(Press::Loop(LoopId::One), 0, LoopSource::Playback);
            stage.play(&mut sizes, at - BEAT / 2);
            let begin = stage.heard.len();
            assert!(press());
            stage.play(&mut sizes, at);
            assert_eq!(store.view().loops[0].state, LoopState::Recording);
            if let Some(to) = to {
                stage.engine.load(to, song.seq).unwrap();
            }
            stage.play(&mut sizes, at + BEAT / 2);
            assert!(press());
            let (mut chunks, mut frames) = (Vec::new(), None);
            while frames.is_none() {
                let more = stage.heard.len() + 1;
                stage.play(&mut sizes, more);
                for e in store.events() {
                    if let StoreEvent::LayerDone { frames: n, .. } = e {
                        frames = Some(n as usize);
                    }
                }
                chunks.extend(store.chunks());
            }
            let mut sound = vec![[0.0; 2]; frames.unwrap()];
            for c in &chunks {
                let from = c.index as usize * CHUNK_FRAMES;
                let sides = c.chunk.left.iter().zip(&c.chunk.right);
                let Some(part) = sound.get_mut(from..) else {
                    continue;
                };
                for (s, (l, r)) in part.iter_mut().zip(sides) {
                    *s = [*l, *r];
                }
            }
            (begin, sound)
        };
        let ((begin, got), (_, want)) = (layer(Some(&routed)), layer(None));
        assert!(got.len() > BEAT - 2048, "{sizes:?}: {}", got.len());
        assert!(got == want, "{sizes:?}: not as without the change");
        // But for the join at its ends it is the track.
        let inner = FADE..got.len() - FADE;
        let heard = &track[begin..][inner.clone()];
        assert!(got[inner] == *heard, "{sizes:?}: not the input");
    }
}

/// With plug-ins that delay the whole mix may have a gap. After it the loop
/// is where it belongs.
#[test]
fn with_delaying_plug_ins_the_loop_comes_back_in_time() {
    let _g = serial();
    for d in delays().filter(|d| *d != NONE) {
        let (song, ways) = tone_song(d);
        for (from, to) in [(0, 1), (1, 0), (1, 3)] {
            let [from, to] = [from, to].map(|k| with_doc(&song, sent(&song.doc, 0, ways[k])));
            for sizes in [&[480][..], &[1, 63, 257, 1024]] {
                let what = format!("{d:?} {sizes:?}");
                let change = Change::play(&from, &to.doc, sizes, FIVE);
                let mut stage = to.stage(*sizes.iter().max().unwrap());
                stage.play(&mut sizes.iter().cycle(), FIVE);
                let later = change.taken + SR as usize;
                let want = &stage.heard[later..FIVE];
                assert!(loudest(want) > 0.1, "{what}");
                same(&change.heard[later..], want, &what);
            }
        }
    }
}
