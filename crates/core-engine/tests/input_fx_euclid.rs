//! Euclidean stage tests (MIDI effects plan Task 2). 120 BPM at 48 kHz: a
//! 1/16 step is 6000 frames, a bar of 8 steps is 48000 frames.

use core_engine::input_fx::{At, ChainClock, InputChain, LiveMsg};
use core_engine::schedule::TempoTable;
use core_model::input_fx::{Euclid, EuclidOrder, EuclidSource, InputFx, InputFxKind};
use core_model::tempo::TempoMap;
use core_model::time::{PPQ, Tick};

const SR: f64 = 48_000.0;
const BLOCK: u64 = 256;

fn euclid(f: impl FnOnce(&mut Euclid)) -> InputChain {
    let mut e = Euclid::default();
    f(&mut e);
    InputChain::new(&[InputFx::new(InputFxKind::Euclidean(e))])
}

fn held(order: EuclidOrder, latch: bool) -> EuclidSource {
    EuclidSource::Held { order, latch }
}

/// Runs `c` for `frames` frames in 256-frame blocks (the last one short,
/// so the run ends at `frames`): `script` events at their frames, then a
/// tick. Playing: the transport runs from schedule
/// frame `from` at 120 BPM; stopped: free-running at 120 BPM. Outputs as
/// `(frame, "on 60 v100" | "off 60")`.
fn run(
    c: &mut InputChain,
    script: &[(u64, LiveMsg)],
    frames: u64,
    playing: bool,
    from: u64,
) -> Vec<(u64, String)> {
    let table = TempoTable::build(&TempoMap::default(), Tick(0), SR);
    let mut out = Vec::new();
    let mut b = 0;
    while b < frames {
        let n = BLOCK.min(frames - b);
        for (f, m) in script.iter().filter(|(f, _)| (b..b + n).contains(f)) {
            let k = (f - b) as u32;
            c.process(
                *m,
                At {
                    block: k,
                    record: i64::from(k),
                },
                &mut |a, m| out.push((b + u64::from(a.block), text(m))),
            );
        }
        let clock = ChainClock {
            frames: n as u32,
            sample_rate: SR,
            bpm: 120.0,
            transport: playing.then_some((&table, from + b)),
            record_lead: 0,
        };
        c.tick(&clock, &mut |a, m| {
            out.push((b + u64::from(a.block), text(m)))
        });
        b += n;
    }
    out
}

fn text(m: LiveMsg) -> String {
    match m {
        LiveMsg::NoteOn {
            pitch, velocity, ..
        } => format!("on {pitch} v{}", velocity >> 9),
        LiveMsg::NoteOff { pitch, .. } => format!("off {pitch}"),
        other => format!("{other:?}"),
    }
}

fn ons(out: &[(u64, String)]) -> Vec<(u64, u8)> {
    out.iter()
        .filter_map(|(f, t)| {
            t.strip_prefix("on ")
                .map(|r| (*f, r.split(' ').next().unwrap().parse().unwrap()))
        })
        .collect()
}

fn pitches(out: &[(u64, String)]) -> Vec<u8> {
    ons(out).into_iter().map(|(_, p)| p).collect()
}

fn press(at: u64, ps: &[u8]) -> Vec<(u64, LiveMsg)> {
    ps.iter().map(|p| (at, LiveMsg::on(*p, 100))).collect()
}

#[test]
fn held_all_at_once_plays_the_held_chord_on_the_hits() {
    let mut c = euclid(|_| {});
    let out = run(&mut c, &press(0, &[60, 64]), 48_000, true, 0);
    // E(3,8) = x..x..x. : steps 0, 3, 6.
    assert_eq!(
        ons(&out),
        vec![
            (0, 60),
            (0, 64),
            (18_000, 60),
            (18_000, 64),
            (36_000, 60),
            (36_000, 64)
        ]
    );
}

#[test]
fn held_up_cycles_through_the_held_notes() {
    let mut c = euclid(|e| e.source = held(EuclidOrder::Up, false));
    let out = run(&mut c, &press(0, &[67, 60, 64]), 4 * 48_000, true, 0);
    assert_eq!(pitches(&out)[..6], [60, 64, 67, 60, 64, 67]);
}

#[test]
fn held_down_and_as_played_orders() {
    let mut c = euclid(|e| e.source = held(EuclidOrder::Down, false));
    let out = run(&mut c, &press(0, &[67, 60, 64]), 48_000, true, 0);
    assert_eq!(pitches(&out), vec![67, 64, 60]);
    let mut c = euclid(|e| e.source = held(EuclidOrder::AsPlayed, false));
    let out = run(&mut c, &press(0, &[67, 60, 64]), 48_000, true, 0);
    assert_eq!(pitches(&out), vec![67, 60, 64]);
}

#[test]
fn own_plays_its_pitch_only_while_the_transport_runs() {
    let mut c = euclid(|e| e.source = EuclidSource::Own { pitch: 36 });
    let out = run(&mut c, &[], 48_000, true, 0);
    assert_eq!(ons(&out), vec![(0, 36), (18_000, 36), (36_000, 36)]);
    assert!(out.iter().all(|(_, t)| t == "on 36 v100" || t == "off 36"));
    let mut c = euclid(|e| e.source = EuclidSource::Own { pitch: 36 });
    assert!(run(&mut c, &[], 48_000, false, 0).is_empty());
}

#[test]
fn the_grid_follows_song_position() {
    let mut c = euclid(|e| e.source = EuclidSource::Own { pitch: 36 });
    // The transport starts at step 3: frame 3 * 6000 on the schedule.
    let out = run(&mut c, &[], 12_000, true, 18_000);
    assert_eq!(ons(&out)[0], (0, 36));
    // Starting at step 1 (not a hit) the first hit is step 3, 12000 later.
    let mut c = euclid(|e| e.source = EuclidSource::Own { pitch: 36 });
    let out = run(&mut c, &[], 24_000, true, 6000);
    assert_eq!(ons(&out), vec![(12_000, 36)]);
    let table = TempoTable::build(&TempoMap::default(), Tick(0), SR);
    assert_eq!(table.tick_to_frame(Tick(3 * (PPQ / 4))), 18_000);
}

#[test]
fn held_while_stopped_starts_at_once_at_the_free_tempo() {
    let mut c = euclid(|_| {});
    let out = run(&mut c, &press(100, &[60]), 48_000, false, 0);
    assert_eq!(ons(&out), vec![(100, 60), (18_100, 60), (36_100, 60)]);
}

#[test]
fn gate_ends_each_note() {
    let mut c = euclid(|e| e.source = EuclidSource::Own { pitch: 36 });
    let out = run(&mut c, &[], 24_000, true, 0);
    assert_eq!(
        out,
        vec![
            (0, "on 36 v100".into()),
            (3000, "off 36".into()),
            (18_000, "on 36 v100".into()),
            (21_000, "off 36".into()),
        ]
    );
}

#[test]
fn fixed_velocity_and_as_played_velocity() {
    let mut c = euclid(|e| e.velocity = Some(50));
    let out = run(&mut c, &press(0, &[60]), 6000, true, 0);
    assert_eq!(out[0].1, "on 60 v50");
    let mut c = euclid(|_| {});
    let out = run(&mut c, &[(0, LiveMsg::on(60, 80))], 6000, true, 0);
    assert_eq!(out[0].1, "on 60 v80");
}

#[test]
fn latch_keeps_playing_after_release() {
    let mut c = euclid(|e| e.source = held(EuclidOrder::AllAtOnce, true));
    let script = vec![(0, LiveMsg::on(60, 100)), (1000, LiveMsg::off(60))];
    let out = run(&mut c, &script, 48_000, true, 0);
    assert_eq!(ons(&out), vec![(0, 60), (18_000, 60), (36_000, 60)]);
    let mut c = euclid(|_| {});
    let out = run(&mut c, &script, 48_000, true, 0);
    assert_eq!(ons(&out), vec![(0, 60)]);
}

#[test]
fn zero_hits_is_silent() {
    let mut c = euclid(|e| e.hits = 0);
    assert!(run(&mut c, &press(0, &[60]), 48_000, true, 0).is_empty());
    let mut c = euclid(|e| {
        e.hits = 0;
        e.source = EuclidSource::Own { pitch: 36 };
    });
    assert!(run(&mut c, &[], 48_000, true, 0).is_empty());
}

#[test]
fn rotation_shifts_the_pattern_right() {
    let mut c = euclid(|e| {
        e.rotation = 1;
        e.source = EuclidSource::Own { pitch: 36 };
    });
    // .x..x..x : steps 1, 4, 7.
    let out = run(&mut c, &[], 48_000, true, 0);
    assert_eq!(
        ons(&out).iter().map(|(f, _)| *f).collect::<Vec<_>>(),
        vec![6000, 24_000, 42_000]
    );
}

#[test]
fn flush_ends_every_sounding_note() {
    let mut c = euclid(|e| e.gate = 200);
    let _ = run(&mut c, &press(0, &[60, 64]), 2000, true, 0);
    let mut out = Vec::new();
    c.flush(At::NOW, &mut |_, m| out.push(text(m)));
    assert_eq!(out, vec!["off 60", "off 64"]);
    let mut again = Vec::new();
    c.flush(At::NOW, &mut |_, m| again.push(text(m)));
    assert!(again.is_empty());
}

#[test]
fn only_held_euclid_wants_ticks_while_stopped() {
    assert!(euclid(|_| {}).wants_ticks_while_stopped());
    assert!(!euclid(|e| e.source = EuclidSource::Own { pitch: 36 }).wants_ticks_while_stopped());
    assert!(!InputChain::new(&[]).wants_ticks_while_stopped());
}
