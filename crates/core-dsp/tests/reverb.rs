//! The Reverb unit (plug-in suite spec §11.2, plan Task 10).

use core_dsp::testing::{
    Event, impulse, noise, normal_or_zero, peak_db, prepared, render, rms_db, sine,
};
use core_dsp::{Category, Effect, Taper, Transport, Unit, descriptor};

const SR: f64 = 48_000.0;
const ID: &str = "reverb";

/// −96 dBFS, the level where a bounce stops.
const BOUNCE_FLOOR: f32 = 1.584_893_2e-5;

const ROOM: f64 = 0.0;
const HALL: f64 = 1.0;
const PLATE: f64 = 2.0;

/// Named parameter values.
type Settings<'a> = &'a [(&'a str, f64)];

fn transport() -> Transport {
    Transport {
        playing: true,
        beats: 0.0,
        tempo_bpm: 120.0,
    }
}

/// The index of the parameter called `name`.
fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("reverb is registered")
        .params
        .iter()
        .position(|p| p.name == name)
        .unwrap_or_else(|| panic!("no parameter {name}"))
}

/// Events at `frame` setting each named parameter.
fn at(frame: usize, values: &[(&str, f64)]) -> Vec<Event> {
    values
        .iter()
        .map(|&(name, value)| Event {
            frame,
            index: idx(name),
            value,
        })
        .collect()
}

/// Events at frame 0 setting each named parameter.
fn at_start(values: &[(&str, f64)]) -> Vec<Event> {
    at(0, values)
}

/// Renders `l` and `r` with these events in 512-frame blocks.
fn run(fx: &mut dyn Effect, l: &[f32], r: &[f32], events: &[Event]) -> (Vec<f32>, Vec<f32>) {
    render(fx, l, r, None, 512, events, &transport())
}

/// A fresh unit with these settings already in place, as after a state
/// load: each set, then `reset` lands every glide.
fn configured(values: &[(&str, f64)]) -> Box<dyn Effect> {
    let mut fx = prepared(ID, SR);
    for &(name, v) in values {
        fx.set_param(idx(name), v);
    }
    fx.reset();
    fx
}

/// A fresh unit at Mix 100 and Pre-Delay 0, then these settings.
fn wet_only(values: &[(&str, f64)]) -> Box<dyn Effect> {
    let mut all = vec![("Mix", 100.0), ("Pre-Delay", 0.0)];
    all.extend_from_slice(values);
    configured(&all)
}

/// The wet impulse response of a fresh unit with these settings (Mix 100,
/// Pre-Delay 0 unless set), `secs` long, left and right.
fn impulse_response(values: &[(&str, f64)], secs: f64) -> (Vec<f32>, Vec<f32>) {
    let n = (secs * SR) as usize;
    let x = impulse(n, 0);
    let mut fx = wet_only(values);
    run(fx.as_mut(), &x, &x, &[])
}

fn secs(s: f64) -> usize {
    (s * SR).round() as usize
}

/// The largest step between neighbouring samples in `y[from..to]` (the
/// first step counted is from `from` to `from + 1`).
fn worst_step(y: &[f32], from: usize, to: usize) -> f32 {
    y[from..to]
        .windows(2)
        .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn the_unit_is_registered_with_its_table() {
    let d = descriptor(ID).expect("reverb is registered");
    assert_eq!(d.name, "Reverb");
    assert_eq!(d.category, Category::Reverb);
    assert!(!d.key_input);
    assert_eq!(d.params.len(), 9);
    // (name, min, max, default, taper, unit, automatable)
    let want: [(&str, f64, f64, f64, Taper, Unit, bool); 9] = [
        ("Model", 0.0, 2.0, 0.0, Taper::Linear, Unit::None, false),
        ("Mix", 0.0, 100.0, 30.0, Taper::Linear, Unit::Percent, true),
        ("Pre-Delay", 0.0, 250.0, 10.0, Taper::Linear, Unit::Ms, true),
        ("Decay", 0.1, 20.0, 1.5, Taper::Log, Unit::Seconds, true),
        ("Size", 0.0, 100.0, 50.0, Taper::Linear, Unit::Percent, true),
        (
            "HF Damping",
            1000.0,
            20_000.0,
            6000.0,
            Taper::Log,
            Unit::Hz,
            true,
        ),
        (
            "Diffusion",
            0.0,
            100.0,
            70.0,
            Taper::Linear,
            Unit::Percent,
            true,
        ),
        (
            "Width",
            0.0,
            100.0,
            100.0,
            Taper::Linear,
            Unit::Percent,
            true,
        ),
        ("Low Cut", 20.0, 1000.0, 20.0, Taper::Log, Unit::Hz, true),
    ];
    for (i, (p, w)) in d.params.iter().zip(want).enumerate() {
        assert_eq!(p.id, i as u32 + 1);
        assert_eq!(
            (
                p.name,
                p.min,
                p.max,
                p.default,
                p.taper,
                p.unit,
                p.automatable
            ),
            w,
            "param {}",
            p.id
        );
        assert!(!p.read_only && !p.affects_latency, "{}", p.name);
    }
    assert_eq!(d.params[0].choices, ["Room", "Hall", "Plate"]);
    assert!(d.params[1..].iter().all(|p| p.choices.is_empty()));
    let names: Vec<&str> = d.presets.iter().map(|p| p.name).collect();
    assert_eq!(
        names,
        [
            "Small Room",
            "Big Room",
            "Hall",
            "Long Hall",
            "Bright Plate",
            "Dark Plate",
            "Short Ambience",
        ]
    );
    let fx = prepared(ID, SR);
    assert_eq!(fx.latency(), 0);
    assert!(fx.gain_reduction_db() <= 0.0);
}

#[test]
fn presets_hold_the_spec_values_and_never_set_mix_to_100() {
    let d = descriptor(ID).expect("reverb is registered");
    let want: [(&str, &[(u32, f64)]); 7] = [
        ("Small Room", &[(1, ROOM), (4, 0.6), (5, 30.0)]),
        ("Big Room", &[(1, ROOM), (4, 1.4), (5, 80.0)]),
        ("Hall", &[(1, HALL), (4, 2.2)]),
        ("Long Hall", &[(1, HALL), (3, 30.0), (4, 4.5)]),
        ("Bright Plate", &[(1, PLATE), (4, 1.8), (6, 12_000.0)]),
        ("Dark Plate", &[(1, PLATE), (4, 2.5), (6, 3500.0)]),
        (
            "Short Ambience",
            &[(1, ROOM), (2, 20.0), (4, 0.3), (7, 90.0)],
        ),
    ];
    for (p, (name, values)) in d.presets.iter().zip(want) {
        assert_eq!(p.name, name);
        let mut got = p.values.to_vec();
        got.sort_by_key(|v| v.0);
        assert_eq!(got, values, "preset {name}");
        let full = core_dsp::preset_values(d, p);
        let mix = full.iter().find(|v| v.0 == 2).map(|v| v.1);
        assert_ne!(mix, Some(100.0), "preset {name} sets Mix to 100");
    }
}

#[test]
fn mix_zero_is_a_bit_exact_null() {
    // Whatever the rest of the settings, Mix 0 gives the input bit for bit.
    let n = 2 * SR as usize;
    let x = noise(3, n);
    let xr = noise(4, n);
    let cases: [&[(&str, f64)]; 3] = [
        &[("Mix", 0.0)],
        &[
            ("Mix", 0.0),
            ("Model", HALL),
            ("Decay", 20.0),
            ("Size", 100.0),
        ],
        &[
            ("Mix", 0.0),
            ("Model", PLATE),
            ("Width", 0.0),
            ("Low Cut", 1000.0),
        ],
    ];
    for (c, values) in cases.iter().enumerate() {
        let mut fx = configured(values);
        let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
        for (i, (a, b)) in x.iter().zip(&l).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "case {c}: left frame {i}");
        }
        for (i, (a, b)) in xr.iter().zip(&r).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "case {c}: right frame {i}");
        }
    }
    // And the reverb is heard once Mix moves off 0.
    let mut fx = prepared(ID, SR);
    let (l, _) = run(fx.as_mut(), &x, &xr, &at_start(&[("Mix", 50.0)]));
    assert_ne!(l, x, "Mix 50 changes the sound");
}

#[test]
fn tail_falls_below_the_bounce_threshold_in_time() {
    // Decay 1.0 s, pre-delay 0, Mix 100, a 0 dBFS impulse: every sample
    // after 2.1 s is below −96 dBFS.
    let (l, r) = impulse_response(&[("Decay", 1.0)], 3.0);
    assert!(
        peak_db(&l[..secs(0.2)]) > -40.0,
        "the reverb rings at all: {} dBFS",
        peak_db(&l[..secs(0.2)])
    );
    for (i, (a, b)) in l.iter().zip(&r).enumerate().skip(secs(2.1)) {
        assert!(
            a.abs() < BOUNCE_FLOOR && b.abs() < BOUNCE_FLOOR,
            "frame {i} ({:.3} s): {a:e}, {b:e}",
            i as f64 / SR
        );
    }
}

/// The frame after which every sample of `l` and `r` is exactly 0.0, or
/// `None` if the last sample is not 0.
fn last_nonzero(l: &[f32], r: &[f32]) -> Option<usize> {
    l.iter().zip(r).rposition(|(a, b)| *a != 0.0 || *b != 0.0)
}

#[test]
fn tail_reaches_exact_zero() {
    // Decay 1.0 s, pre-delay 0, Mix 100, a 0 dBFS impulse: every sample
    // after 6.0 s is exactly 0.0, with no denormal hiss and no limit cycle.
    let (l, r) = impulse_response(&[("Decay", 1.0)], 7.0);
    let last = last_nonzero(&l, &r).expect("the reverb rings");
    assert!(
        last < secs(6.0),
        "the tail is not 0.0 by 6.0 s: last nonzero frame {last} ({:.3} s)",
        last as f64 / SR
    );
}

#[test]
fn tail_reaches_exact_zero_within_six_decays_for_every_model() {
    // The bound comes from the decay time: 300 dB of decay (1.0 down to the
    // 1e-15 flush level) takes 5 decay times at 60 dB per decay; one more
    // decay time is margin. It holds for each model, at the largest size,
    // with a longer decay, and after a loud burst of noise.
    let cases: [(&str, Settings, f64); 5] = [
        ("Hall", &[("Model", HALL), ("Decay", 1.0)], 1.0),
        ("Plate", &[("Model", PLATE), ("Decay", 1.0)], 1.0),
        (
            "Hall at size 100",
            &[("Model", HALL), ("Decay", 1.0), ("Size", 100.0)],
            1.0,
        ),
        (
            "Room, decay 2.5, bright",
            &[("Decay", 2.5), ("HF Damping", 20_000.0)],
            2.5,
        ),
        ("Plate, decay 0.3", &[("Model", PLATE), ("Decay", 0.3)], 0.3),
    ];
    for (what, values, decay) in cases {
        let bound = secs(6.0 * decay);
        let (l, r) = impulse_response(values, 6.0 * decay + 1.0);
        let last = last_nonzero(&l, &r).expect("the reverb rings");
        assert!(
            last < bound,
            "{what}: the tail is not 0.0 by {:.2} s (last nonzero at {:.3} s)",
            bound as f64 / SR,
            last as f64 / SR
        );
    }
    // Half a second of full-scale noise, then silence: 0.0 within six decay
    // times of the input's end.
    let burst = secs(0.5);
    let n = burst + secs(7.0);
    let mut x = noise(21, n);
    let mut xr = noise(22, n);
    for s in x[burst..].iter_mut().chain(xr[burst..].iter_mut()) {
        *s = 0.0;
    }
    for s in x[..burst].iter_mut().chain(xr[..burst].iter_mut()) {
        *s *= 2.0;
    }
    let mut fx = wet_only(&[("Decay", 1.0)]);
    let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
    let last = last_nonzero(&l, &r).expect("the reverb rings");
    assert!(
        last < burst + secs(6.0),
        "after noise: last nonzero at {:.3} s",
        last as f64 / SR
    );
}

#[test]
fn longer_decay_rings_longer() {
    // Energy 1–2 s after the impulse: decay 4 s is ≥ 10 dB above decay 1 s.
    let window = |decay: f64| {
        let (l, _) = impulse_response(&[("Decay", decay)], 2.0);
        rms_db(&l[secs(1.0)..secs(2.0)])
    };
    let (short, long) = (window(1.0), window(4.0));
    assert!(
        long - short >= 10.0,
        "decay 4 s: {long:.1} dB, decay 1 s: {short:.1} dB"
    );
}

/// The first frame whose magnitude reaches −60 dBFS.
fn first_arrival(y: &[f32]) -> usize {
    y.iter()
        .position(|s| s.abs() >= 1e-3)
        .expect("the impulse arrives")
}

#[test]
fn each_model_has_its_own_tuning() {
    // The three impulse responses differ, and the first reflection's
    // energy arrives at each model's shortest line (at size 50, ×0.975),
    // read one modulation depth late and one frame after it is written:
    // Plate 13.71 + 0.4 ms, Room 23.13 + 0.25 ms, Hall 43.73 + 0.5 ms.
    let ir = |model: f64| impulse_response(&[("Model", model)], 0.5);
    let (room, hall, plate) = (ir(ROOM), ir(HALL), ir(PLATE));
    assert_ne!(room.0, hall.0, "Room and Hall differ");
    assert_ne!(room.0, plate.0, "Room and Plate differ");
    assert_ne!(hall.0, plate.0, "Hall and Plate differ");
    let arrival = |y: &(Vec<f32>, Vec<f32>)| first_arrival(&y.0).min(first_arrival(&y.1));
    let (r, h, p) = (arrival(&room), arrival(&hall), arrival(&plate));
    assert!(h > r && r > p, "arrivals: Plate {p}, Room {r}, Hall {h}");
    for (what, got, ms, depth) in [
        ("Plate", p, 13.71, 0.4),
        ("Room", r, 23.13, 0.25),
        ("Hall", h, 43.73, 0.5),
    ] {
        let want = (ms * 0.975 + depth) * SR / 1000.0 + 1.0;
        assert!(
            (got as f64 - want).abs() <= 3.0,
            "{what}: first arrival at frame {got}, want about {want:.1}"
        );
    }
    // Energy in the first 60 ms: Hall's is mostly still to come.
    let early = |y: &(Vec<f32>, Vec<f32>)| rms_db(&y.0[..secs(0.06)]);
    let late = |y: &(Vec<f32>, Vec<f32>)| rms_db(&y.0[secs(0.06)..secs(0.12)]);
    assert!(
        early(&hall) - late(&hall) < early(&room) - late(&room),
        "Hall's energy comes later than Room's"
    );
}

/// A ringing tail: 0.5 s of sines (200 Hz left, 300 Hz right, −6 dBFS,
/// whole cycles, so each ends at a zero crossing), then silence, `len`
/// long in all. A smooth tail, so a jump at a switch stands out.
fn ringing_input(len: usize) -> (Vec<f32>, Vec<f32>) {
    let tone = secs(0.5);
    let mut x = sine(200.0, SR, len, -6.0);
    let mut xr = sine(300.0, SR, len, -6.0);
    for s in x[tone..].iter_mut().chain(xr[tone..].iter_mut()) {
        *s = 0.0;
    }
    (x, xr)
}

/// A unit for the ringing tail: Room, decay 2 s, Mix 100.
fn ringing_unit() -> Box<dyn Effect> {
    wet_only(&[("Decay", 2.0)])
}

#[test]
fn model_switch_while_ringing_does_not_click() {
    // Room → Plate mid-tail: the largest step between samples in the
    // 100 ms from the switch is no larger than the largest before it.
    // Again under a tone that plays on, where Plate settles a little louder
    // than Room: no larger than the largest of Room's before the switch
    // and of Plate's own steady state over the same span.
    let n = secs(1.2);
    let switch = secs(0.6);
    let (tail_l, tail_r) = ringing_input(n);
    let (tone_l, tone_r) = (sine(200.0, SR, n, -6.0), sine(300.0, SR, n, -6.0));
    let ev = at(switch, &[("Model", PLATE)]);
    // Under the tone, Diffusion 0 makes the new model's first echo a plain
    // delayed copy of the input, which steps unless the input fades in too.
    for (what, x, xr) in [
        ("mid-tail", &tail_l, &tail_r),
        ("under a tone", &tone_l, &tone_r),
    ] {
        let tone = what != "mid-tail";
        let unit = |model: f64| {
            if tone {
                wet_only(&[("Decay", 2.0), ("Diffusion", 0.0), ("Model", model)])
            } else {
                wet_only(&[("Decay", 2.0), ("Model", model)])
            }
        };
        let mut fx = unit(ROOM);
        let (l, r) = run(fx.as_mut(), x, xr, &ev);
        let mut plate = unit(PLATE);
        let plate = run(plate.as_mut(), x, xr, &[]);
        for (side, y, own) in [("left", &l, &plate.0), ("right", &r, &plate.1)] {
            let mut before = worst_step(y, secs(0.4), switch);
            if tone {
                before = before.max(worst_step(own, secs(0.4), switch + secs(0.1)));
            }
            let around = worst_step(y, switch - 1, switch + secs(0.1));
            assert!(before > 0.0, "{what}, {side}: the reverb rings");
            assert!(
                around <= before,
                "{what}, {side}: a step of {around} at the switch against {before} before it"
            );
        }
        // The switch happened: what follows is not Room's.
        let mut room = unit(ROOM);
        let (keep, _) = run(room.as_mut(), x, xr, &[]);
        assert_ne!(
            keep[switch + secs(0.1)..],
            l[switch + secs(0.1)..],
            "{what}"
        );
        if what == "mid-tail" {
            // The tail fades out over 10 ms (480 frames, silent on the
            // 480th), and the new model starts clear: with no input it
            // stays silent.
            let last = last_nonzero(&l, &r).expect("the tail rings");
            assert_eq!(
                last,
                switch + 478,
                "the fade-out ends 10 ms after the switch"
            );
        }
    }
}

#[test]
fn two_model_switches_on_one_frame_keep_the_playing_path() {
    let n = secs(1.2);
    let switch = secs(0.6);
    let (x, xr) = ringing_input(n);
    let render_with = |extra: &[(&str, f64)]| {
        let mut ev = Vec::new();
        for &(name, v) in extra {
            ev.push(Event {
                frame: switch,
                index: idx(name),
                value: v,
            });
        }
        let mut fx = ringing_unit();
        run(fx.as_mut(), &x, &xr, &ev)
    };
    // Room → Plate → Room on one frame: Room never stops playing, so the
    // output is the same as with no switch at all.
    let none = render_with(&[]);
    let back = render_with(&[("Model", PLATE), ("Model", ROOM)]);
    assert!(
        none.0
            .iter()
            .zip(&back.0)
            .all(|(a, b)| a.to_bits() == b.to_bits())
            && none
                .1
                .iter()
                .zip(&back.1)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
        "a switch there and back on one frame changes the sound"
    );
    // Room → Plate → Hall on one frame: Room fades out and Hall fades in,
    // exactly as one switch from Room to Hall would.
    let one = render_with(&[("Model", HALL)]);
    let two = render_with(&[("Model", PLATE), ("Model", HALL)]);
    for (i, (a, b)) in one.0.iter().zip(&two.0).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "left frame {i}");
    }
    for (i, (a, b)) in one.1.iter().zip(&two.1).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "right frame {i}");
    }
    let before = worst_step(&two.0, secs(0.4), switch);
    let around = worst_step(&two.0, switch - 1, switch + secs(0.05));
    assert!(around <= before, "step {around} against {before}");
}

#[test]
fn a_switch_back_during_the_fade_does_not_click() {
    // Room → Plate, then back to Room 5 ms later (mid fade-out), then to
    // Hall 15 ms after that (mid fade-in): every step stays within the
    // tail's own.
    let n = secs(1.2);
    let switch = secs(0.6);
    let (x, xr) = ringing_input(n);
    let mut ev = at(switch, &[("Model", PLATE)]);
    ev.extend(at(switch + secs(0.005), &[("Model", ROOM)]));
    ev.extend(at(switch + secs(0.02), &[("Model", HALL)]));
    let mut fx = ringing_unit();
    let (l, r) = run(fx.as_mut(), &x, &xr, &ev);
    for (side, y) in [("left", &l), ("right", &r)] {
        let before = worst_step(y, secs(0.4), switch);
        let around = worst_step(y, switch - 1, switch + secs(0.08));
        assert!(around <= before, "{side}: step {around} against {before}");
    }
}

#[test]
fn the_input_fades_with_the_output_on_a_switch() {
    // The reverb's input fades with its output, so the new model starts
    // from silence: an impulse on the switch's silent frame (the 480th,
    // 10 ms on) is never heard, while one 5 ms later (at half level
    // on the way back in) is.
    let n = secs(1.0);
    let switch = secs(0.2);
    let silent = switch + 479;
    for (at_frame, heard) in [(silent, false), (silent + 240, true)] {
        let x = impulse(n, at_frame);
        let mut fx = wet_only(&[]);
        let (l, r) = run(fx.as_mut(), &x, &x, &at(switch, &[("Model", PLATE)]));
        let loud = peak_db(&l).max(peak_db(&r));
        if heard {
            assert!(
                loud > -60.0,
                "an impulse after the switch is heard ({loud} dBFS)"
            );
        } else {
            assert!(
                l.iter().chain(&r).all(|s| *s == 0.0),
                "an impulse on the silent frame is heard ({loud} dBFS)"
            );
        }
    }
}

#[test]
fn width_zero_is_mono() {
    // Width 0, Mix 100, different noise on each side: left == right, bit
    // for bit; at Width 100 the sides differ.
    let n = SR as usize;
    let x = noise(41, n);
    let xr = noise(42, n);
    for model in [ROOM, HALL, PLATE] {
        let mut fx = wet_only(&[("Width", 0.0), ("Model", model)]);
        let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
        assert!(peak_db(&l) > -40.0, "model {model}: the reverb is heard");
        for (i, (a, b)) in l.iter().zip(&r).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "model {model}: frame {i}");
        }
    }
    let mut fx = wet_only(&[]);
    let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
    assert_ne!(l, r, "Width 100 is stereo");
}

#[test]
fn automation_is_the_same_for_every_block_size() {
    // Every parameter moves, the model switches mid-tail, at frames that
    // fall inside blocks; any split gives the same output.
    let n = 2 * SR as usize;
    let x = noise(51, n);
    let xr = noise(52, n);
    let mut ev = at_start(&[("Mix", 80.0), ("Pre-Delay", 40.0)]);
    ev.extend(at(
        3001,
        &[
            ("Decay", 6.0),
            ("Size", 90.0),
            ("HF Damping", 2500.0),
            ("Diffusion", 20.0),
        ],
    ));
    ev.extend(at(
        20_011,
        &[("Width", 30.0), ("Low Cut", 400.0), ("Pre-Delay", 180.0)],
    ));
    ev.extend(at(40_007, &[("Model", HALL)]));
    ev.extend(at(40_100, &[("Model", PLATE)]));
    ev.extend(at(70_003, &[("Mix", 10.0), ("Size", 5.0), ("Decay", 0.2)]));
    let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
    for block in [1, 17, 64, 480, 4096] {
        let mut fx = prepared(ID, SR);
        let got = render(fx.as_mut(), &x, &xr, None, block, &ev, &transport());
        match &want {
            None => want = Some(got),
            Some(w) => {
                for (i, (a, b)) in w.0.iter().zip(&got.0).enumerate() {
                    assert_eq!(a.to_bits(), b.to_bits(), "block {block}, left {i}");
                }
                for (i, (a, b)) in w.1.iter().zip(&got.1).enumerate() {
                    assert_eq!(a.to_bits(), b.to_bits(), "block {block}, right {i}");
                }
            }
        }
    }
}

#[test]
fn extreme_settings_stay_normal_after_an_impulse() {
    // The longest decay at the largest size, and the shortest at the
    // smallest: 10 s after an impulse, every sample is 0.0 or normal.
    let n = 10 * SR as usize;
    let x = impulse(n, 0);
    for values in [
        [
            ("Decay", 20.0),
            ("Size", 100.0),
            ("HF Damping", 1000.0),
            ("Model", HALL),
        ],
        [
            ("Decay", 0.1),
            ("Size", 0.0),
            ("HF Damping", 20_000.0),
            ("Model", PLATE),
        ],
    ] {
        let mut fx = wet_only(&values);
        let (l, r) = run(fx.as_mut(), &x, &x, &[]);
        for (i, (a, b)) in l.iter().zip(&r).enumerate() {
            assert!(
                normal_or_zero(*a) && normal_or_zero(*b),
                "{values:?}: frame {i} is {a:e}, {b:e}"
            );
        }
    }
}

/// An in-place radix-2 FFT of `re` + i·`im` (length a power of two).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nr;
            }
        }
        len <<= 1;
    }
}

/// The largest magnitude, in dB, of the spectrum of `y`.
fn spectrum_peak_db(y: &[f32]) -> f64 {
    let mut re: Vec<f64> = y.iter().map(|&s| f64::from(s)).collect();
    let mut im = vec![0.0; re.len()];
    fft(&mut re, &mut im);
    let peak = re
        .iter()
        .zip(&im)
        .map(|(a, b)| a.hypot(*b))
        .fold(0.0f64, f64::max);
    20.0 * peak.log10()
}

#[test]
fn max_gain_bounds_the_measured_response() {
    // The loop gain is at most the largest per-line feedback gain g (the
    // Hadamard matrix is orthonormal, damping and linear reads never
    // boost), so a steady sine gains at most 0.8·√2 / (1 − g): the inputs
    // feed 8 lines at 0.5, each output sums 4 lines at 0.4. g is largest
    // for Plate's shortest line at Size 0 and Decay 20 s.
    let d = descriptor(ID).expect("reverb is registered");
    let shortest_s = 13.71e-3 * 0.35;
    let g = 10f64.powf(-3.0 * shortest_s / 20.0);
    let bound = 20.0 * (0.8 * 2f64.sqrt() / (1.0 - g)).log10();
    assert!(
        bound <= f64::from(d.max_gain_db),
        "analytic bound {bound:.1} dB over max_gain_db {}",
        d.max_gain_db
    );
    // Measured: the spectrum of each model's impulse response at its
    // loudest settings (2^20 frames, about 22 s, long enough to ring out
    // more than 60 dB at Decay 20 s).
    let n = 1 << 20;
    let x = impulse(n, 0);
    for model in [ROOM, HALL, PLATE] {
        let mut fx = wet_only(&[
            ("Model", model),
            ("Decay", 20.0),
            ("Size", 0.0),
            ("HF Damping", 20_000.0),
            ("Low Cut", 20.0),
        ]);
        let (l, r) = run(fx.as_mut(), &x, &x, &[]);
        let got = spectrum_peak_db(&l).max(spectrum_peak_db(&r));
        assert!(
            got > 20.0,
            "model {model}: a long decay resonates ({got:.1} dB)"
        );
        assert!(
            got <= f64::from(d.max_gain_db),
            "model {model}: measured {got:.1} dB over max_gain_db {}",
            d.max_gain_db
        );
    }
}
