//! No unit allocates or frees while processing (plug-in suite spec §9).

use core_dsp::testing::{noise, prepared};
use core_dsp::{Transport, registry};
use core_engine::rt_check::{self, CountingAlloc};

#[global_allocator]
static A: CountingAlloc = CountingAlloc;

const SR: f64 = 48_000.0;
const BLOCK: usize = 512;

#[test]
fn no_effect_allocates_while_processing() {
    let t = Transport {
        playing: true,
        beats: 0.0,
        tempo_bpm: 120.0,
    };
    for d in registry() {
        let mut fx = prepared(d.id, SR);
        let src_l = noise(1, BLOCK);
        let src_r = noise(2, BLOCK);
        let key_l = noise(3, BLOCK);
        let key_r = noise(4, BLOCK);
        let mut l = vec![0.0f32; BLOCK];
        let mut r = vec![0.0f32; BLOCK];
        let auto: Vec<usize> = d
            .params
            .iter()
            .enumerate()
            .filter(|(_, p)| p.automatable && !p.read_only)
            .map(|(i, _)| i)
            .collect();
        let before = rt_check::count();
        rt_check::arm();
        for b in 0..200 {
            l.copy_from_slice(&src_l);
            r.copy_from_slice(&src_r);
            // A keyed unit alternates keyed and unkeyed blocks, so both
            // paths run under the counter.
            let key = (d.key_input && b % 2 == 0).then_some((&key_l[..], &key_r[..]));
            let half = BLOCK / 2;
            let (l1, l2) = l.split_at_mut(half);
            let (r1, r2) = r.split_at_mut(half);
            let (k1, k2) = match key {
                Some((kl, kr)) => (
                    Some((&kl[..half], &kr[..half])),
                    Some((&kl[half..], &kr[half..])),
                ),
                None => (None, None),
            };
            fx.process(l1, r1, k1, &t);
            // An event on every automatable parameter, mid-block.
            for &i in &auto {
                let p = &d.params[i];
                let n = (b % 7) as f64 / 6.0;
                fx.set_param(i, p.min + (p.max - p.min) * n);
            }
            fx.process(l2, r2, k2, &t);
            let _ = fx.gain_reduction_db();
            let _ = fx.latency();
        }
        fx.reset();
        rt_check::disarm();
        assert_eq!(
            rt_check::count() - before,
            0,
            "{}: allocations while processing",
            d.id
        );
    }
}
