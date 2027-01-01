use core_engine::backend::{BlockInfo, InstrumentNode, StereoBuf};
use core_engine::graph::exec::{Graph, InsertInit, Runner};
use core_engine::graph::{
    EffectNode, GraphSpec, InputSpec, InsertSpec, NodeSpec, ProcessStatus, StripSpec, Tap,
    TestMode, TestNode, plan,
};
use core_engine::input::MonitorRoute;
use core_engine::render::{Faults, Sink};
use core_engine::schedule::TargetIdx;
use core_model::ids::{LaneId, OutputPathId, PluginInstanceId};
use core_model::lane::MonitorMode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A spec under construction plus the test node of every insert, in
/// global insert order. The last strip added is master.
#[derive(Clone)]
struct Net {
    spec: GraphSpec,
    modes: Vec<(TestMode, u32)>,
    /// The inserts with ports.
    ports: Vec<usize>,
    max_frames: u32,
}

impl Net {
    fn new() -> Net {
        Net {
            spec: GraphSpec {
                nodes: Vec::new(),
                master: 0,
            },
            modes: Vec::new(),
            ports: Vec::new(),
            max_frames: 1024,
        }
    }

    fn strip(&mut self, inputs: &[usize], inserts: &[(TestMode, u32)]) -> usize {
        let mut s = StripSpec::new(None);
        s.inputs = inputs
            .iter()
            .map(|&from| InputSpec {
                from,
                tap: Tap::Post,
                gain: 1.0,
            })
            .collect();
        for (mode, latency) in inserts {
            s.inserts.push(InsertSpec {
                instance: Some(PluginInstanceId(self.modes.len() as u64)),
                latency: *latency,
                bypass: false,
                sidechain: None,
            });
            self.modes.push((mode.clone(), *latency));
        }
        self.spec.nodes.push(NodeSpec::Strip(s));
        self.spec.master = self.spec.nodes.len() - 1;
        self.spec.master
    }

    fn strip_mut(&mut self, i: usize) -> &mut StripSpec {
        match &mut self.spec.nodes[i] {
            NodeSpec::Strip(s) => s,
            NodeSpec::Instrument { .. } | NodeSpec::Regions { .. } => panic!("not a strip"),
        }
    }

    fn graph(&self) -> Graph {
        let p = plan(&self.spec, 96_000).unwrap();
        Graph::build(&self.spec, &p, self.max_frames, |idx, _| self.fresh(idx))
    }

    /// The test node of insert `idx`.
    fn fresh(&self, idx: usize) -> InsertInit {
        let (m, l) = &self.modes[idx];
        let node = TestNode::new(m.clone(), *l);
        InsertInit::Fresh(Box::new(match self.ports.contains(&idx) {
            true => node.with_ports(1024),
            false => node,
        }))
    }

    /// Its graph with the inserts of the one it replaces.
    fn adopting(&self) -> Graph {
        let p = plan(&self.spec, 96_000).unwrap();
        Graph::build(&self.spec, &p, self.max_frames, |idx, _| {
            InsertInit::Adopt(idx)
        })
    }
}

fn nonzero(v: &[f32]) -> Vec<(usize, f32)> {
    v.iter()
        .enumerate()
        .filter(|(_, x)| **x != 0.0)
        .map(|(i, x)| (i, *x))
        .collect()
}

/// S (impulse) feeds X (latency 0), Y (latency 100) and Z (37 + 213);
/// master sums them.
fn three_paths() -> Net {
    let mut n = Net::new();
    let s = n.strip(&[], &[(TestMode::Impulse, 0)]);
    let x = n.strip(&[s], &[(TestMode::Gain(1.0), 0)]);
    let y = n.strip(&[s], &[(TestMode::Gain(1.0), 100)]);
    let z = n.strip(
        &[s],
        &[(TestMode::Gain(1.0), 37), (TestMode::Gain(1.0), 213)],
    );
    n.strip(&[x, y, z], &[]);
    n
}

#[test]
fn impulse_arrives_at_master_on_the_same_sample_on_every_path() {
    let net = three_paths();
    assert_eq!(net.graph().latency(), 250);
    for sizes in [&[128u32][..], &[1, 7, 64][..]] {
        let mut r = Runner::serial(net.graph());
        let (l, rr) = r.render(1000, sizes);
        assert_eq!(nonzero(&l), vec![(250, 3.0)], "{sizes:?}");
        assert_eq!(nonzero(&rr), vec![(250, 3.0)]);
    }
}

#[test]
fn bypass_keeps_timing() {
    let mut net = three_paths();
    net.strip_mut(2).inserts[0].bypass = true;
    let mut r = Runner::serial(net.graph());
    let (l, _) = r.render(1000, &[256]);
    assert_eq!(nonzero(&l), vec![(250, 3.0)]);
}

#[test]
fn sidechain_is_aligned_to_its_insert() {
    let mut n = Net::new();
    let k = n.strip(&[], &[(TestMode::Impulse, 0)]);
    let s = n.strip(&[], &[(TestMode::Impulse, 0)]);
    let p = n.strip(
        &[s],
        &[(TestMode::Gain(1.0), 50), (TestMode::AddSidechain, 0)],
    );
    n.strip_mut(p).inserts[1].sidechain = Some(InputSpec {
        from: k,
        tap: Tap::Post,
        gain: 1.0,
    });
    n.strip(&[p], &[]);
    let mut r = Runner::serial(n.graph());
    let (l, _) = r.render(300, &[64]);
    assert_eq!(nonzero(&l), vec![(50, 2.0)]);
}

fn noise_into_master() -> Net {
    let mut n = Net::new();
    let s = n.strip(
        &[],
        &[(
            TestMode::Noise {
                seed: 1,
                level: 0.25,
            },
            0,
        )],
    );
    n.strip(&[s], &[]);
    n
}

#[test]
fn muted_edges_are_silent_and_unmetered() {
    let mut r = Runner::serial(noise_into_master().graph());
    let (l, _) = r.render(256, &[256]);
    assert!(!nonzero(&l).is_empty());
    assert!(r.shared().meter(0).unwrap().take().0 > 0.0);
    assert!(r.shared().meter(1).unwrap().take().0 > 0.0);

    let mut net = noise_into_master();
    net.strip_mut(1).inputs[0].gain = 0.0;
    net.strip_mut(0).audible = false;
    let mut r = Runner::serial(net.graph());
    let (l, _) = r.render(256, &[256]);
    assert!(nonzero(&l).is_empty());
    assert_eq!(r.shared().meter(0).unwrap().take(), (0.0, 0.0));

    let mut net = noise_into_master();
    net.strip_mut(1).audible = false;
    let mut r = Runner::serial(net.graph());
    let (l, _) = r.render(256, &[256]);
    assert!(nonzero(&l).is_empty(), "a muted master writes silence");
}

fn faulty(mode: TestMode) {
    let mut n = Net::new();
    let s = n.strip(
        &[],
        &[
            (
                TestMode::Noise {
                    seed: 7,
                    level: 0.25,
                },
                0,
            ),
            (mode, 0),
        ],
    );
    n.strip(&[s], &[]);
    let mut r = Runner::serial(n.graph());
    let mut l = [0.0f32; 64];
    let mut rr = [0.0f32; 64];
    for block in 1..=16 {
        assert!(r.block(64, &mut l, &mut rr));
        assert!(nonzero(&l).is_empty(), "block {block} is silenced");
        let f = r.shared().take_faults();
        assert_eq!(
            f.contains(Faults::PLUGIN_FAULT),
            block == 16,
            "block {block}"
        );
    }
    assert_eq!(r.shared().take_plugin_faults(), vec![PluginInstanceId(1)]);
    assert!(r.shared().take_plugin_faults().is_empty(), "read once");
    assert!(r.block(64, &mut l, &mut rr));
    assert!(
        !nonzero(&l).is_empty(),
        "the bypassed insert passes the noise"
    );
}

#[test]
fn faulty_insert_is_zeroed_then_bypassed() {
    faulty(TestMode::Nan);
}

#[test]
fn error_status_counts_as_fault() {
    faulty(TestMode::Error);
}

#[test]
fn placeholder_inserts_pass_audio() {
    let net = noise_into_master();
    let mut with = net.spec.clone();
    if let NodeSpec::Strip(s) = &mut with.nodes[0] {
        s.inserts.push(InsertSpec {
            instance: Some(PluginInstanceId(9)),
            latency: 0,
            bypass: false,
            sidechain: None,
        });
    }
    let p = plan(&with, 96_000).unwrap();
    let g = Graph::build(&with, &p, 1024, |idx, _| {
        if idx == 0 {
            InsertInit::Fresh(Box::new(TestNode::new(
                TestMode::Noise {
                    seed: 1,
                    level: 0.25,
                },
                0,
            )))
        } else {
            InsertInit::Placeholder
        }
    });
    let (a, _) = Runner::serial(g).render(512, &[128]);
    let (b, _) = Runner::serial(net.graph()).render(512, &[128]);
    assert_eq!(a, b);
}

/// S (noise) feeds X (latency 0) and Y (×0.5, latency 40); master's
/// input from X carries a 40-frame compensation delay.
fn compensated() -> Net {
    let mut n = Net::new();
    let s = n.strip(
        &[],
        &[(
            TestMode::Noise {
                seed: 5,
                level: 0.25,
            },
            0,
        )],
    );
    let x = n.strip(&[s], &[(TestMode::Gain(1.0), 0)]);
    let y = n.strip(&[s], &[(TestMode::Gain(0.5), 40)]);
    n.strip(&[x, y], &[]);
    n
}

#[test]
fn same_shape_adoption_keeps_delay_state() {
    let net = compensated();
    let (reference, _) = Runner::serial(net.graph()).render(200, &[50]);
    let mut r = Runner::serial(net.graph());
    let (first, _) = r.render(100, &[50]);
    // Same structure, new master gain: everything is adopted.
    let mut louder = compensated();
    louder.strip_mut(3).gain_l = 2.0;
    louder.strip_mut(3).gain_r = 2.0;
    assert_eq!(louder.spec.shape(), net.spec.shape());
    let p = plan(&louder.spec, 96_000).unwrap();
    let g = Graph::build(&louder.spec, &p, 1024, |idx, _| InsertInit::Adopt(idx));
    r.replace_graph(g);
    let (second, _) = r.render(100, &[50]);
    assert_eq!(first, reference[..100].to_vec());
    let doubled: Vec<f32> = reference[100..].iter().map(|x| x * 2.0).collect();
    assert_eq!(second, doubled);
}

#[test]
fn structural_change_keeps_instances() {
    let net = noise_into_master();
    let (reference, _) = Runner::serial(net.graph()).render(200, &[50]);
    let mut r = Runner::serial(net.graph());
    let _ = r.render(100, &[50]);
    // Add a silent strip feeding master: a new shape, the noise insert adopted.
    let mut wider = Net::new();
    let s = wider.strip(
        &[],
        &[(
            TestMode::Noise {
                seed: 1,
                level: 0.25,
            },
            0,
        )],
    );
    let q = wider.strip(&[], &[]);
    wider.strip(&[s, q], &[]);
    assert_ne!(wider.spec.shape(), net.spec.shape());
    let p = plan(&wider.spec, 96_000).unwrap();
    let g = Graph::build(&wider.spec, &p, 1024, |idx, _| InsertInit::Adopt(idx));
    r.replace_graph(g);
    let (second, _) = r.render(100, &[50]);
    assert_eq!(second, reference[100..].to_vec());
}

struct Dc(f32);

impl InstrumentNode for Dc {
    fn midi(&mut self, _: u32, _: &[u8]) {}
    fn render(&mut self, frames: u32, out: &mut StereoBuf) {
        out.left[..frames as usize].fill(self.0);
        out.right[..frames as usize].fill(-self.0);
    }
    fn reset(&mut self) {}
}

#[test]
fn instrument_nodes_render_their_sink() {
    let mut s = StripSpec::new(None);
    s.inputs.push(InputSpec {
        from: 0,
        tap: Tap::Post,
        gain: 1.0,
    });
    let spec = GraphSpec {
        nodes: vec![
            NodeSpec::Instrument {
                target: TargetIdx(2),
                latency: 0,
                outputs: 1,
            },
            NodeSpec::Strip(s),
        ],
        master: 1,
    };
    let p = plan(&spec, 96_000).unwrap();
    let g = Graph::build(&spec, &p, 256, |_, _| InsertInit::Placeholder);
    assert_eq!(g.instruments(), 1 << 2);
    let mut r = Runner::serial(g);
    *r.sinks_mut().get_mut(2).unwrap() = Some(Sink::Instrument(Box::new(Dc(0.5))));
    let (l, rr) = r.render(64, &[64]);
    assert!(l.iter().all(|x| *x == 0.5) && rr.iter().all(|x| *x == -0.5));
}

#[test]
fn a_repeated_instrument_target_renders_its_sink_once() {
    let mut s = StripSpec::new(None);
    s.inputs.push(InputSpec {
        from: 0,
        tap: Tap::Post,
        gain: 1.0,
    });
    s.inputs.push(InputSpec {
        from: 1,
        tap: Tap::Post,
        gain: 1.0,
    });
    let spec = GraphSpec {
        nodes: vec![
            NodeSpec::Instrument {
                target: TargetIdx(2),
                latency: 0,
                outputs: 1,
            },
            NodeSpec::Instrument {
                target: TargetIdx(2),
                latency: 0,
                outputs: 1,
            },
            NodeSpec::Strip(s),
        ],
        master: 2,
    };
    let p = plan(&spec, 96_000).unwrap();
    let g = Graph::build(&spec, &p, 256, |_, _| InsertInit::Placeholder);
    let mut r = Runner::serial(g);
    *r.sinks_mut().get_mut(2).unwrap() = Some(Sink::Instrument(Box::new(Dc(0.5))));
    let (l, _) = r.render(64, &[64]);
    assert!(
        l.iter().all(|x| *x == 0.5),
        "only the first node of a target renders it"
    );
}

#[test]
fn bypass_line_follows_the_spec_latency() {
    // The node reports latency 0 but the spec (what plan compensates) says 50.
    let mut n = Net::new();
    let s = n.strip(&[], &[(TestMode::Impulse, 0)]);
    let x = n.strip(&[s], &[(TestMode::Gain(1.0), 0)]);
    n.strip(&[x], &[]);
    n.strip_mut(x).inserts[0].latency = 50;
    n.strip_mut(x).inserts[0].bypass = true;
    let p = plan(&n.spec, 96_000).unwrap();
    assert_eq!(p.latency, 50);
    let g = Graph::build(&n.spec, &p, 1024, |idx, _| {
        let mode = if idx == 0 {
            TestMode::Impulse
        } else {
            TestMode::Gain(1.0)
        };
        InsertInit::Fresh(Box::new(TestNode::new(mode, 0)))
    });
    let (l, _) = Runner::serial(g).render(200, &[64]);
    assert_eq!(nonzero(&l), vec![(50, 1.0)]);
}

#[test]
fn adopted_bypass_line_is_rebuilt_for_a_new_latency() {
    let mut n = Net::new();
    let s = n.strip(&[], &[(TestMode::Impulse, 0)]);
    let x = n.strip(&[s], &[(TestMode::Gain(1.0), 0)]);
    n.strip(&[x], &[]);
    let mut r = Runner::serial(n.graph());
    let _ = r.render(64, &[64]);
    // Same instance, now reported at latency 50 and bypassed; a fresh
    // impulse source shows where the bypass line puts the audio.
    n.strip_mut(x).inserts[0].latency = 50;
    n.strip_mut(x).inserts[0].bypass = true;
    let p = plan(&n.spec, 96_000).unwrap();
    let g = Graph::build(&n.spec, &p, 1024, |idx, _| {
        if idx == 0 {
            InsertInit::Fresh(Box::new(TestNode::new(TestMode::Impulse, 0)))
        } else {
            InsertInit::Adopt(idx)
        }
    });
    r.replace_graph(g);
    let (l, _) = r.render(200, &[64]);
    assert_eq!(nonzero(&l), vec![(50, 1.0)]);
}

#[test]
fn re_entering_bypass_does_not_replay_stale_audio() {
    let mut n = Net::new();
    let s = n.strip(
        &[],
        &[
            (
                TestMode::Noise {
                    seed: 9,
                    level: 0.25,
                },
                0,
            ),
            (TestMode::Gain(1.0), 100),
        ],
    );
    n.strip(&[s], &[]);
    let mut r = Runner::serial(n.graph());
    let swap = |r: &mut Runner, n: &mut Net, bypass: bool| {
        n.strip_mut(s).inserts[1].bypass = bypass;
        let p = plan(&n.spec, 96_000).unwrap();
        r.replace_graph(Graph::build(&n.spec, &p, 1024, |idx, _| {
            InsertInit::Adopt(idx)
        }));
    };
    let _ = r.render(300, &[64]);
    swap(&mut r, &mut n, true);
    let _ = r.render(300, &[64]);
    swap(&mut r, &mut n, false);
    let _ = r.render(300, &[64]);
    swap(&mut r, &mut n, true);
    let (l, _) = r.render(200, &[64]);
    assert!(
        nonzero(&l[..100]).is_empty(),
        "the bypass line starts silent"
    );
    assert!(!nonzero(&l[100..]).is_empty());
}

#[test]
fn pre_tap_of_an_instrument_reads_its_output() {
    // Master reads the instrument pre-fader through a 10-frame compensation
    // delay (Y's insert has latency 10).
    let mut y = StripSpec::new(None);
    y.inserts.push(InsertSpec {
        instance: None,
        latency: 10,
        bypass: false,
        sidechain: None,
    });
    let mut m = StripSpec::new(None);
    m.inputs.push(InputSpec {
        from: 0,
        tap: Tap::Pre,
        gain: 1.0,
    });
    m.inputs.push(InputSpec {
        from: 1,
        tap: Tap::Post,
        gain: 1.0,
    });
    let spec = GraphSpec {
        nodes: vec![
            NodeSpec::Instrument {
                target: TargetIdx(2),
                latency: 0,
                outputs: 1,
            },
            NodeSpec::Strip(y),
            NodeSpec::Strip(m),
        ],
        master: 2,
    };
    let p = plan(&spec, 96_000).unwrap();
    let g = Graph::build(&spec, &p, 256, |_, _| {
        InsertInit::Fresh(Box::new(TestNode::new(TestMode::Gain(1.0), 10)))
    });
    let mut r = Runner::serial(g);
    *r.sinks_mut().get_mut(2).unwrap() = Some(Sink::Instrument(Box::new(Dc(0.5))));
    let (l, _) = r.render(128, &[64]);
    assert!(l[..10].iter().all(|x| *x == 0.0));
    assert!(l[10..].iter().all(|x| *x == 0.5));
}

// ---- Taps at an insert ----

/// An edge from port `port` of insert `insert` of strip `from`.
fn port(from: usize, insert: u16, port: u16) -> InputSpec {
    InputSpec {
        from,
        tap: Tap::Insert { insert, port },
        gain: 1.0,
    }
}

const NOISE: TestMode = TestMode::Noise {
    seed: 11,
    level: 0.25,
};

/// The noise that [`with_ports`] puts into its channel, times `gain`.
fn noise_times(gain: f32, frames: usize) -> Vec<u32> {
    let mut n = Net::new();
    n.strip(&[], &[(NOISE, 0)]);
    let (l, _) = Runner::serial(n.graph()).render(frames, &[64]);
    l.iter().map(|x| (x * gain).to_bits()).collect()
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// 0 noise → 1 a channel whose insert has ports and passes nothing else on,
/// then a gain of `after`; its ports `routed` → 2 a bus. Master hears the
/// channel or, with `bus`, the bus.
fn with_ports(routed: &[u16], after: f32, bus: bool) -> Net {
    let mut n = Net::new();
    let s = n.strip(&[], &[(NOISE, 0)]);
    let c = n.strip(
        &[s],
        &[(TestMode::Gain(0.0), 0), (TestMode::Gain(after), 0)],
    );
    n.ports.push(1);
    let b = n.strip(&[], &[]);
    n.strip_mut(b).inputs = routed.iter().map(|p| port(c, 0, *p)).collect();
    let m = n.strip(&[c, b], &[]);
    n.strip_mut(m).inputs[usize::from(!bus)].gain = 0.0;
    n
}

const CUTS: [&[u32]; 5] = [&[1], &[64], &[480], &[1024], &[1, 63, 257, 1024]];

#[test]
fn an_impulse_from_an_insert_tap_lands_with_the_rest() {
    for place in 0..16 {
        let late = |bit: u32| if place & (1 << bit) != 0 { 100 } else { 0 };
        let (before, after, on_bus, own) = (late(0), late(1), late(2), late(3));
        let mut n = Net::new();
        let gain = TestMode::Gain(1.0);
        let s = n.strip(&[], &[(TestMode::Impulse, 0)]);
        let inserts = [
            (gain.clone(), before),
            (gain.clone(), own),
            (gain.clone(), after),
        ];
        let c = n.strip(&[s], &inserts);
        n.ports.push(2);
        let b = n.strip(&[], &[(gain, on_bus)]);
        n.strip_mut(b).inputs = vec![port(c, 1, 0)];
        // The bus alone, too, so that it is known to be there.
        for channel in [1.0, 0.0] {
            let mut n = n.clone();
            let m = n.strip(&[c, b], &[]);
            n.strip_mut(m).inputs[0].gain = channel;
            let at = (before + own + after.max(on_bus)) as usize;
            assert_eq!(n.graph().latency(), at as u64);
            for sizes in CUTS {
                let (l, r) = Runner::serial(n.graph()).render(1500, sizes);
                // The impulse, the port that stays in the channel, and the
                // one that comes through the bus.
                let want = vec![(at, channel * 1.5 + 0.25)];
                let what = format!("{before} {own} {after} {on_bus} in {sizes:?}");
                assert_eq!(nonzero(&l), want, "{what}");
                assert_eq!(nonzero(&r), want, "{what}");
            }
        }
    }
}

/// A port that goes straight to master waits there for what comes after its
/// insert, as the other one does behind its bus.
#[test]
fn an_impulse_from_a_tap_waits_for_the_later_inserts() {
    for before in [0, 100] {
        let mut n = Net::new();
        let gain = TestMode::Gain(1.0);
        let s = n.strip(&[], &[(TestMode::Impulse, 0)]);
        let inserts = [
            (gain.clone(), before),
            (gain.clone(), 0),
            (gain.clone(), 300),
        ];
        let c = n.strip(&[s], &inserts);
        n.ports.push(2);
        let b = n.strip(&[], &[(gain, 40)]);
        n.strip_mut(b).inputs = vec![port(c, 1, 1)];
        let m = n.strip(&[c, b], &[]);
        n.strip_mut(m).inputs.push(port(c, 1, 0));
        let p = plan(&n.spec, 96_000).unwrap();
        assert_eq!(p.input_delays[m], vec![0, 260, 300]);
        let at = before as usize + 300;
        // All of it, and each edge by itself.
        for (gains, want) in [
            ([1.0, 1.0, 1.0], 1.75),
            ([1.0, 0.0, 0.0], 1.0),
            ([0.0, 1.0, 0.0], 0.5),
            ([0.0, 0.0, 1.0], 0.25),
        ] {
            for (x, gain) in n.strip_mut(m).inputs.iter_mut().zip(gains) {
                x.gain = gain;
            }
            for sizes in CUTS {
                let (l, r) = Runner::serial(n.graph()).render(1000, sizes);
                assert_eq!(nonzero(&l), vec![(at, want)], "{gains:?} in {sizes:?}");
                assert_eq!(nonzero(&r), vec![(at, want)], "{gains:?} in {sizes:?}");
            }
        }
    }
}

/// An insert can listen to a port: it hears that alone, in time.
#[test]
fn a_sidechain_can_be_fed_by_a_port() {
    let mut n = Net::new();
    let gain = TestMode::Gain(1.0);
    let s = n.strip(&[], &[(TestMode::Impulse, 0)]);
    let c = n.strip(&[s], &[(gain.clone(), 30), (gain.clone(), 300)]);
    n.ports.push(1);
    let b = n.strip(&[], &[(gain, 50), (TestMode::AddSidechain, 0)]);
    n.strip(&[b], &[]);
    for (k, want) in [(0, 0.25), (1, 0.5)] {
        n.strip_mut(b).inserts[1].sidechain = Some(port(c, 0, k));
        for sizes in CUTS {
            let (l, _) = Runner::serial(n.graph()).render(600, sizes);
            assert_eq!(nonzero(&l), vec![(50, want)], "port {k} in {sizes:?}");
        }
    }
}

/// `plan` refuses a strip that feeds itself, and `build` drops the edge: the
/// port is not routed by it, and stays in the channel.
#[test]
fn a_port_routed_to_its_own_strip_stays_in_it() {
    let n = with_ports(&[], 1.0, false);
    let p = plan(&n.spec, 96_000).unwrap();
    for as_key in [false, true] {
        let mut own = n.clone();
        let strip = own.strip_mut(1);
        if as_key {
            strip.inserts[1].sidechain = Some(port(1, 0, 0));
        } else {
            strip.inputs.push(port(1, 0, 0));
        }
        assert!(plan(&own.spec, 96_000).is_err());
        let g = Graph::build(&own.spec, &p, 1024, |i, _| own.fresh(i));
        let (l, _) = Runner::serial(g).render(1000, &[64]);
        assert_eq!(bits(&l), noise_times(0.75, 1000), "as a key: {as_key}");
    }
}

#[test]
fn a_routed_port_leaves_the_channel() {
    for sizes in CUTS {
        let heard = |routed: &[u16], bus| {
            let g = with_ports(routed, 1.0, bus).graph();
            bits(&Runner::serial(g).render(3000, sizes).0)
        };
        assert_eq!(heard(&[0], true), noise_times(0.25, 3000));
        assert_eq!(heard(&[0], false), noise_times(0.5, 3000));
        assert_eq!(heard(&[1], true), noise_times(0.5, 3000));
        assert_eq!(heard(&[1], false), noise_times(0.25, 3000));
        assert_eq!(heard(&[0, 1], true), noise_times(0.75, 3000));
        assert!(
            heard(&[0, 1], false)
                .iter()
                .all(|x| f32::from_bits(*x) == 0.0)
        );
    }
}

#[test]
fn an_unrouted_port_stays_in_it() {
    let g = with_ports(&[], 1.0, false).graph();
    let mut r = Runner::serial(g);
    let want = noise_times(0.75, 384);
    assert_eq!(bits(&r.render(128, &[64]).0), want[..128]);
    // And it comes back to it when its edge goes.
    for (at, routed) in [(128, &[1u16][..]), (256, &[])] {
        r.replace_graph(with_ports(routed, 1.0, false).adopting());
        let gain = if routed.is_empty() { 0.75 } else { 0.25 };
        let want = &noise_times(gain, 384)[at..at + 128];
        assert_eq!(bits(&r.render(128, &[64]).0), want, "{routed:?}");
    }
}

#[test]
fn later_inserts_do_not_touch_a_port() {
    let bus = |after| {
        let g = with_ports(&[0], after, true).graph();
        bits(&Runner::serial(g).render(1000, &[64]).0)
    };
    assert_eq!(bus(0.0), noise_times(0.25, 1000));
    assert_eq!(bus(1.0), bus(0.0));
}

/// Passes sound on and hands out a port at 0.25, come what may; goes wrong
/// in the blocks `bad`.
struct Turns {
    block: usize,
    bad: std::ops::Range<usize>,
    how: Wrong,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Wrong {
    Status,
    Sound,
    Port,
    NoPort,
}

impl EffectNode for Turns {
    fn latency(&self) -> u32 {
        0
    }
    fn process(&mut self, _: u32, io: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        let bad = self.bad.contains(&self.block);
        self.block += 1;
        match self.how {
            Wrong::Status if bad => return ProcessStatus::Error,
            Wrong::Sound if bad => io.left[0] = f32::NAN,
            _ => {}
        }
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
    fn read_port(&mut self, _: u16, out: &mut StereoBuf, frames: usize) -> bool {
        let bad = self.bad.contains(&(self.block - 1));
        if bad && self.how == Wrong::NoPort {
            return false;
        }
        out.left[..frames].fill(0.25);
        out.right[..frames].fill(0.25);
        if bad && self.how == Wrong::Port {
            out.right[frames - 1] = f32::INFINITY;
        }
        true
    }
}

/// 0 a channel with one insert, whose port 0 → 1 master.
fn port_alone(bypass: bool, init: InsertInit) -> Graph {
    let mut n = Net::new();
    let c = n.strip(&[], &[(TestMode::Gain(1.0), 0)]);
    n.strip_mut(c).inserts[0].bypass = bypass;
    let m = n.strip(&[], &[]);
    n.strip_mut(m).inputs = vec![port(c, 0, 0)];
    let p = plan(&n.spec, 96_000).unwrap();
    let mut init = Some(init);
    Graph::build(&n.spec, &p, 64, |_, _| init.take().unwrap())
}

fn turns(bad: std::ops::Range<usize>, how: Wrong) -> InsertInit {
    let block = 0;
    InsertInit::Fresh(Box::new(Turns { block, bad, how }))
}

/// One block of 64 of the left and right channels.
fn block(r: &mut Runner) -> Vec<f32> {
    let (mut l, mut rr) = ([1.0f32; 64], [1.0f32; 64]);
    assert!(r.block(64, &mut l, &mut rr));
    [l, rr].concat()
}

const SOUND: [f32; 128] = [0.25; 128];
const SILENCE: [f32; 128] = [0.0; 128];

/// The port's buffer goes over to a graph of the same shape with the last
/// block in it, which must not be heard again.
#[test]
fn a_bypassed_insert_hands_out_silence() {
    let mut r = Runner::serial(port_alone(false, turns(0..0, Wrong::Status)));
    for _ in 0..2 {
        assert_eq!(block(&mut r), SOUND);
        assert_eq!(block(&mut r), SOUND);
        r.replace_graph(port_alone(true, InsertInit::Adopt(0)));
        for _ in 0..3 {
            assert_eq!(block(&mut r), SILENCE, "bypassed");
        }
        r.replace_graph(port_alone(false, InsertInit::Adopt(0)));
    }
    assert_eq!(block(&mut r), SOUND);
    r.replace_graph(port_alone(false, InsertInit::Placeholder));
    for _ in 0..3 {
        assert_eq!(block(&mut r), SILENCE, "a placeholder");
    }
    // An insert that is not in the graph it should come from.
    let mut r = Runner::serial(port_alone(false, turns(0..0, Wrong::Status)));
    assert_eq!(block(&mut r), SOUND);
    r.replace_graph(port_alone(false, InsertInit::Adopt(7)));
    for _ in 0..3 {
        assert_eq!(block(&mut r), SILENCE, "a missing one");
    }
}

#[test]
fn an_insert_that_fails_hands_out_silence() {
    for how in [Wrong::Status, Wrong::Sound, Wrong::Port, Wrong::NoPort] {
        // For two blocks: they are silent, and no other.
        let mut r = Runner::serial(port_alone(false, turns(2..4, how)));
        for i in 0..6 {
            let want = if (2..4).contains(&i) { SILENCE } else { SOUND };
            assert_eq!(block(&mut r), want, "{how:?}, block {i}");
        }
        assert!(r.shared().take_plugin_faults().is_empty());
        // For good: bypassed after 16 blocks, whatever it does then.
        let mut r = Runner::serial(port_alone(false, turns(2..18, how)));
        for i in 0..24 {
            let heard = i < 2 || (how == Wrong::NoPort && i >= 18);
            let want = if heard { SOUND } else { SILENCE };
            assert_eq!(block(&mut r), want, "{how:?}, block {i}");
        }
        let faults = r.shared().take_plugin_faults();
        assert_eq!(faults.is_empty(), how == Wrong::NoPort, "{how:?}");
    }
}

/// Plays 0.5, and hands out 0.25 and 0.125; port `bad` goes wrong in blocks 2
/// and 3.
struct OneBadPort {
    block: usize,
    bad: u16,
}

impl EffectNode for OneBadPort {
    fn latency(&self) -> u32 {
        0
    }
    fn process(&mut self, _: u32, io: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        self.block += 1;
        io.left.fill(0.5);
        io.right.fill(0.5);
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
    fn read_port(&mut self, port: u16, out: &mut StereoBuf, frames: usize) -> bool {
        let level = if port == 0 { 0.25 } else { 0.125 };
        out.left[..frames].fill(level);
        out.right[..frames].fill(level);
        if port == self.bad && matches!(self.block, 3 | 4) {
            out.left[0] = f32::NAN;
        }
        true
    }
}

/// One port that goes wrong silences all that its insert gives, the channel
/// and the other port too, whichever of them it is.
#[test]
fn one_bad_port_silences_the_insert() {
    for bad in [0, 1] {
        let mut n = Net::new();
        let c = n.strip(&[], &[(TestMode::Gain(1.0), 0)]);
        let m = n.strip(&[c], &[]);
        n.strip_mut(m).inputs.extend([port(c, 0, 0), port(c, 0, 1)]);
        let p = plan(&n.spec, 96_000).unwrap();
        let mut r = Runner::serial(Graph::build(&n.spec, &p, 64, |_, _| {
            InsertInit::Fresh(Box::new(OneBadPort { block: 0, bad }))
        }));
        for i in 0..6 {
            let want = if matches!(i, 2 | 3) { 0.0 } else { 0.875 };
            assert_eq!(block(&mut r), [want; 128], "port {bad}, block {i}");
        }
    }
}

/// As a looper does: giving it its ports empties them, and a block that it
/// skips takes them away.
#[derive(Default)]
struct Forgets {
    mask: u8,
    full: bool,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

impl EffectNode for Forgets {
    fn latency(&self) -> u32 {
        0
    }
    fn process(&mut self, _: u32, io: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        self.calls.lock().unwrap().push("process");
        self.full = self.mask != 0;
        if !self.full {
            io.left.fill(0.25);
            io.right.fill(0.25);
        }
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
    fn skipped(&mut self) {
        self.calls.lock().unwrap().push("skipped");
        self.mask = 0;
    }
    fn set_ports(&mut self, mask: u8) {
        self.calls.lock().unwrap().push("set_ports");
        self.mask = mask;
        self.full = false;
    }
    fn read_port(&mut self, _: u16, out: &mut StereoBuf, frames: usize) -> bool {
        self.calls.lock().unwrap().push("read_port");
        out.left[..frames].fill(0.25);
        out.right[..frames].fill(0.25);
        self.full
    }
}

/// An insert is given its ports before every block, the first after a bypass
/// too, and never between a block and the reading of its ports.
#[test]
fn ports_are_given_before_every_block() {
    let node = Forgets::default();
    let calls = Arc::clone(&node.calls);
    let mut r = Runner::serial(port_alone(false, InsertInit::Fresh(Box::new(node))));
    let expect = |r: &mut Runner, sound: [f32; 128], want: &[&str]| {
        for i in 0..3 {
            assert_eq!(block(r), sound, "block {i}");
            assert_eq!(
                std::mem::take(&mut *calls.lock().unwrap()),
                want,
                "block {i}"
            );
        }
    };
    let played = ["set_ports", "process", "read_port"];
    for _ in 0..2 {
        expect(&mut r, SOUND, &played);
        r.replace_graph(port_alone(true, InsertInit::Adopt(0)));
        expect(&mut r, SILENCE, &["skipped"]);
        r.replace_graph(port_alone(false, InsertInit::Adopt(0)));
    }
    expect(&mut r, SOUND, &played);
}

/// A port's buffer is made anew with the others for larger blocks.
#[test]
fn a_port_follows_a_larger_block() {
    let mut n = with_ports(&[0], 1.0, true);
    n.max_frames = 64;
    let mut g = n.graph();
    g.prepare(1024);
    // The node itself has room for that from the start.
    let (l, _) = Runner::serial(g).render(3000, &[1024]);
    assert_eq!(bits(&l), noise_times(0.25, 3000));
}

/// Keeps the lead of the live input that it was told of last.
struct Hears(Arc<AtomicU64>);

impl EffectNode for Hears {
    fn latency(&self) -> u32 {
        0
    }
    fn process(&mut self, _: u32, _: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
    fn process_block(
        &mut self,
        _: u32,
        _: &mut StereoBuf,
        _: Option<&StereoBuf>,
        info: &BlockInfo,
    ) -> ProcessStatus {
        self.0.store(info.live_lead, Ordering::Relaxed);
        ProcessStatus::Ok
    }
}

/// A loop brings no live sound with it: 0 Regions, which is live → 1 a
/// channel with ports → 2 a bus that listens, beside 3 an instrument that is
/// 300 late, which makes the regions read ahead.
#[test]
fn a_port_does_not_count_as_live() {
    let path = OutputPathId(0);
    let told = |edge: InputSpec| {
        let mut n = Net::new();
        n.spec.nodes.push(NodeSpec::Regions { path });
        let c = n.strip(&[0], &[(TestMode::Gain(1.0), 0)]);
        let b = n.strip(&[], &[(TestMode::Gain(1.0), 0)]);
        n.strip_mut(b).inputs = vec![edge];
        let late = n.strip(&[], &[(TestMode::Gain(1.0), 300)]);
        n.strip(&[c, b, late], &[]);
        let p = plan(&n.spec, 96_000).unwrap();
        assert_eq!(p.leads[0], 300);
        let leads = [(); 2].map(|_| Arc::new(AtomicU64::new(u64::MAX)));
        let g = Graph::build(&n.spec, &p, 64, |idx, _| match leads.get(idx) {
            Some(lead) => InsertInit::Fresh(Box::new(Hears(Arc::clone(lead)))),
            None => InsertInit::Fresh(Box::new(TestNode::new(TestMode::Gain(1.0), 300))),
        });
        let mut r = Runner::serial(g);
        r.set_monitor(vec![MonitorRoute {
            lane: LaneId(1),
            path,
            left: 0,
            right: 0,
            mode: MonitorMode::Input,
            armed: false,
        }]);
        block(&mut r);
        leads.map(|l| l.load(Ordering::Relaxed))
    };
    let whole = InputSpec {
        tap: Tap::Post,
        ..port(1, 0, 0)
    };
    assert_eq!(told(whole), [300, 300], "the channel's own sound is live");
    assert_eq!(told(port(1, 0, 0)), [300, 0], "its loops are not");
}
