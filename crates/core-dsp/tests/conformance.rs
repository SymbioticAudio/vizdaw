//! Rules every registered unit keeps (plug-in suite spec §9, §10, §18).
//! Each test loops over `registry()` and names the unit in its message.

use core_dsp::testing::{Event, impulse, noise, normal_or_zero, peak_db, prepared, render};
use core_dsp::{ParamSpec, Transport, UnitDescriptor, registry};
use proptest::prelude::*;

const SR: f64 = 48_000.0;

fn transport() -> Transport {
    Transport {
        playing: true,
        beats: 0.0,
        tempo_bpm: 120.0,
    }
}

/// A stereo pair of buffers.
type Pair<'a> = (&'a [f32], &'a [f32]);

fn stepped(p: &ParamSpec) -> bool {
    !p.choices.is_empty()
}

/// The first automatable parameter that is not a choice.
fn first_continuous(d: &UnitDescriptor) -> Option<usize> {
    d.params
        .iter()
        .position(|p| p.automatable && !p.read_only && !stepped(p))
}

fn assert_finite(id: &str, what: &str, l: &[f32], r: &[f32]) {
    for (i, (a, b)) in l.iter().zip(r).enumerate() {
        assert!(
            a.is_finite() && b.is_finite(),
            "{id}: {what}: non-finite output at frame {i}: {a}, {b}"
        );
    }
}

#[test]
fn ids_ascend_from_one_without_gaps_and_names_are_unique() {
    assert!(!registry().is_empty(), "the registry has units");
    let mut unit_ids = Vec::new();
    for d in registry() {
        assert!(!unit_ids.contains(&d.id), "{}: unit id repeats", d.id);
        unit_ids.push(d.id);
        assert!(!d.params.is_empty(), "{}: no parameters", d.id);
        let mut names = Vec::new();
        for (i, p) in d.params.iter().enumerate() {
            assert_eq!(
                p.id,
                i as u32 + 1,
                "{}: param {} has id {}",
                d.id,
                p.name,
                p.id
            );
            assert!(!p.name.is_empty(), "{}: param {} has no name", d.id, p.id);
            assert!(
                !names.contains(&p.name),
                "{}: param name {} repeats",
                d.id,
                p.name
            );
            names.push(p.name);
        }
        assert!(d.state_version >= 1, "{}: state_version", d.id);
    }
}

#[test]
fn defaults_are_in_range_and_choice_ranges_match_their_texts() {
    for d in registry() {
        for p in d.params {
            let who = format!("{}: {}", d.id, p.name);
            assert!(
                p.min.is_finite() && p.max.is_finite() && p.min < p.max,
                "{who}: range"
            );
            assert!(
                p.default.is_finite() && p.min <= p.default && p.default <= p.max,
                "{who}: default {} outside {}…{}",
                p.default,
                p.min,
                p.max
            );
            if stepped(p) {
                assert_eq!(p.min, 0.0, "{who}: a choice starts at 0");
                assert_eq!(
                    p.max,
                    (p.choices.len() - 1) as f64,
                    "{who}: a choice ends at len − 1"
                );
                assert_eq!(
                    p.default,
                    p.default.round(),
                    "{who}: a choice default is a step"
                );
                assert!(p.choices.len() >= 2, "{who}: one choice only");
            }
            if p.taper == core_dsp::Taper::Log {
                assert!(p.min > 0.0, "{who}: a log taper needs min > 0");
            }
        }
    }
}

#[test]
fn every_unit_declares_its_largest_gain() {
    for d in registry() {
        assert!(
            d.max_gain_db.is_finite() && d.max_gain_db >= 0.0,
            "{}: max_gain_db {}",
            d.id,
            d.max_gain_db
        );
    }
}

#[test]
fn read_only_and_latency_params_are_never_automatable() {
    for d in registry() {
        for p in d.params {
            if p.read_only || p.affects_latency {
                assert!(!p.automatable, "{}: {} is automatable", d.id, p.name);
            }
        }
    }
}

#[test]
fn presets_are_in_range_unique_and_known() {
    for d in registry() {
        assert!(
            (1..=8).contains(&d.presets.len()),
            "{}: {} presets",
            d.id,
            d.presets.len()
        );
        let mut names = Vec::new();
        for pr in d.presets {
            assert!(!pr.name.is_empty(), "{}: a preset has no name", d.id);
            assert!(
                !names.contains(&pr.name),
                "{}: preset {} repeats",
                d.id,
                pr.name
            );
            names.push(pr.name);
            let mut seen = Vec::new();
            for &(id, v) in pr.values {
                let p = d
                    .params
                    .iter()
                    .find(|p| p.id == id)
                    .unwrap_or_else(|| panic!("{}: preset {} names param {id}", d.id, pr.name));
                assert!(
                    !p.read_only,
                    "{}: preset {} sets read-only {}",
                    d.id, pr.name, p.name
                );
                assert!(
                    v.is_finite() && p.min <= v && v <= p.max,
                    "{}: preset {} sets {} to {v}",
                    d.id,
                    pr.name,
                    p.name
                );
                if stepped(p) {
                    assert_eq!(
                        v,
                        v.round(),
                        "{}: preset {} sets choice {} to {v}",
                        d.id,
                        pr.name,
                        p.name
                    );
                }
                assert!(
                    !seen.contains(&id),
                    "{}: preset {} sets {id} twice",
                    d.id,
                    pr.name
                );
                seen.push(id);
            }
        }
    }
}

#[test]
fn hostile_param_values_give_finite_output() {
    let x = noise(1, SR as usize);
    let xr = noise(2, SR as usize);
    for d in registry() {
        for (index, p) in d.params.iter().enumerate() {
            for hostile in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300] {
                let mut fx = prepared(d.id, SR);
                let ev = [Event {
                    frame: 0,
                    index,
                    value: hostile,
                }];
                let (l, r) = render(fx.as_mut(), &x, &xr, None, 512, &ev, &transport());
                assert_finite(d.id, &format!("{} = {hostile}", p.name), &l, &r);
                if d.key_input {
                    let (l, r) = render(
                        fx.as_mut(),
                        &x,
                        &xr,
                        Some((&xr, &x)),
                        512,
                        &ev,
                        &transport(),
                    );
                    assert_finite(d.id, &format!("{} = {hostile} with a key", p.name), &l, &r);
                }
            }
        }
    }
}

#[test]
fn nan_and_inf_input_never_reach_the_output() {
    let n = SR as usize;
    let bad: Vec<f32> = (0..512)
        .map(|i| match i % 3 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            _ => f32::NEG_INFINITY,
        })
        .collect();
    let mut x = bad.clone();
    x.extend(noise(5, n));
    let mut xr = bad.clone();
    xr.extend(noise(6, n));
    let clean_l = noise(8, n + 512);
    let clean_r = noise(9, n + 512);
    for d in registry() {
        let mut cases: Vec<(&str, Pair, Option<Pair>)> = vec![("input", (&x, &xr), None)];
        if d.key_input {
            cases.push(("key", (&clean_l, &clean_r), Some((&x, &xr))));
            cases.push((
                "input under a clean key",
                (&x, &xr),
                Some((&clean_l, &clean_r)),
            ));
        }
        for (what, (l_in, r_in), key) in cases {
            let mut fx = prepared(d.id, SR);
            let (l, r) = render(fx.as_mut(), l_in, r_in, key, 512, &[], &transport());
            for (i, (a, b)) in l.iter().zip(&r).enumerate() {
                assert!(
                    a.is_finite() && b.is_finite(),
                    "{}: NaN/inf in the {what} reached frame {i}",
                    d.id
                );
                if i >= 512 {
                    assert!(
                        normal_or_zero(*a) && normal_or_zero(*b),
                        "{}: after NaN/inf in the {what}, frame {i} is {a}, {b}",
                        d.id
                    );
                }
            }
        }
    }
}

#[test]
fn silence_after_an_impulse_is_never_subnormal() {
    let n = 10 * SR as usize;
    let x = impulse(n, 0);
    for d in registry() {
        let mut fx = prepared(d.id, SR);
        let (l, r) = render(fx.as_mut(), &x, &x, None, 512, &[], &transport());
        for (i, (a, b)) in l.iter().zip(&r).enumerate() {
            assert!(
                normal_or_zero(*a) && normal_or_zero(*b),
                "{}: frame {i} is {a:e}, {b:e}",
                d.id
            );
        }
    }
}

#[test]
fn output_is_identical_for_every_block_size() {
    let n = 3 * SR as usize;
    let x = noise(7, n);
    let xr = noise(17, n);
    for d in registry() {
        let mut events = Vec::new();
        if let Some(index) = first_continuous(d) {
            let p = &d.params[index];
            events.push(Event {
                frame: 4800,
                index,
                value: p.max,
            });
            events.push(Event {
                frame: 52_000,
                index,
                value: p.default,
            });
        }
        let key = d.key_input.then_some((&xr[..], &x[..]));
        let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
        for block in [1, 17, 64, 480, 4096] {
            let mut fx = prepared(d.id, SR);
            let got = render(fx.as_mut(), &x, &xr, None, block, &events, &transport());
            match &want {
                None => want = Some(got),
                Some(w) => {
                    for (i, (a, b)) in w.0.iter().zip(&got.0).enumerate() {
                        assert_eq!(
                            a.to_bits(),
                            b.to_bits(),
                            "{}: block {block}, left frame {i}",
                            d.id
                        );
                    }
                    for (i, (a, b)) in w.1.iter().zip(&got.1).enumerate() {
                        assert_eq!(
                            a.to_bits(),
                            b.to_bits(),
                            "{}: block {block}, right frame {i}",
                            d.id
                        );
                    }
                }
            }
        }
        if let Some(key) = key {
            let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
            for block in [1, 17, 64, 480, 4096] {
                let mut fx = prepared(d.id, SR);
                let got = render(
                    fx.as_mut(),
                    &x,
                    &xr,
                    Some(key),
                    block,
                    &events,
                    &transport(),
                );
                match &want {
                    None => want = Some(got),
                    Some(w) => assert!(
                        w.0.iter()
                            .zip(&got.0)
                            .all(|(a, b)| a.to_bits() == b.to_bits())
                            && w.1
                                .iter()
                                .zip(&got.1)
                                .all(|(a, b)| a.to_bits() == b.to_bits()),
                        "{}: block {block} with a key differs",
                        d.id
                    ),
                }
            }
        }
    }
}

fn automatable(d: &UnitDescriptor) -> Vec<usize> {
    d.params
        .iter()
        .enumerate()
        .filter(|(_, p)| p.automatable && !p.read_only)
        .map(|(i, _)| i)
        .collect()
}

/// A plain value from a 0–1 position over the parameter's range.
fn plain_at(p: &ParamSpec, n: f64) -> f64 {
    let v = p.min + (p.max - p.min) * n;
    if stepped(p) { v.round() } else { v }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn random_settings_never_blow_up(
        start in proptest::collection::vec(0.0f64..=1.0, 32),
        events in proptest::collection::vec((0usize..24_000, 0usize..32, 0.0f64..=1.0), 0..24),
        block in 1usize..=4096,
        seed in 1u64..1000,
        keyed in any::<bool>(),
    ) {
        let n = 24_000;
        let x = noise(seed, n);
        let xr = noise(seed + 1000, n);
        let k = noise(seed + 2000, n);
        for d in registry() {
            let auto = automatable(d);
            let mut ev: Vec<Event> = auto
                .iter()
                .enumerate()
                .map(|(j, &index)| Event { frame: 0, index, value: plain_at(&d.params[index], start[j % start.len()]) })
                .collect();
            if !auto.is_empty() {
                for &(frame, which, pos) in &events {
                    let index = auto[which % auto.len()];
                    ev.push(Event { frame, index, value: plain_at(&d.params[index], pos) });
                }
            }
            ev.sort_by_key(|e| e.frame);
            let key = (keyed && d.key_input).then_some((&k[..], &x[..]));
            let mut fx = prepared(d.id, SR);
            let (l, r) = render(fx.as_mut(), &x, &xr, key, block, &ev, &transport());
            for (i, (a, b)) in l.iter().zip(&r).enumerate() {
                prop_assert!(a.is_finite() && b.is_finite(), "{}: frame {i} not finite", d.id);
            }
            // A blow-up is unbounded growth: the output may not exceed the
            // loudest input (and key) by more than the unit's largest static
            // gain plus 6 dB of transient margin.
            let mut input_peak = peak_db(&x).max(peak_db(&xr));
            if key.is_some() {
                input_peak = input_peak.max(peak_db(&k));
            }
            let bound = input_peak + f64::from(d.max_gain_db) + 6.0;
            let peak = peak_db(&l).max(peak_db(&r));
            prop_assert!(
                peak <= bound,
                "{}: peak {peak} dBFS over the bound {bound} (block {block})",
                d.id
            );
        }
    }
}
