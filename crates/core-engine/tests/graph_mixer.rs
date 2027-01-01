use core_engine::fixtures::{Builder, demo_document};
use core_engine::graph::dsp::strip_gains;
use core_engine::graph::mixer::{MixerGraph, mixer_spec};
use core_engine::graph::{InputSpec, InstrumentFeed, NodeSpec, StripSpec, Tap, VcaControlSpec};
use core_engine::schedule::TargetIdx;
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::command::{Command, GroupCmd, MixerCmd};
use core_model::document::{DestKind, Document, DocumentRepr, Settings};
use core_model::ids::{AnyId, Counters, PluginInstanceId, StripId, VcaId};
use core_model::looper::LOOPER_ID;
use core_model::mixer::{
    AuxSend, GAIN_FLOOR_DB, GAIN_MAX_DB, Mixer, Output, PluginFormat, PluginRef, PluginSlot,
    StripKind, Swatch, pan_gains,
};
use std::f32::consts::FRAC_1_SQRT_2;

fn strip(spec: &core_engine::graph::GraphSpec, i: usize) -> &StripSpec {
    match &spec.nodes[i] {
        NodeSpec::Strip(s) => s,
        NodeSpec::Instrument { .. } => panic!("node {i} is an instrument"),
        NodeSpec::Regions { .. } => panic!("node {i} is a regions node"),
    }
}

fn post(from: usize, gain: f32) -> InputSpec {
    InputSpec {
        from,
        tap: Tap::Post,
        gain,
    }
}

fn zero(_: &PluginSlot) -> u32 {
    0
}

#[test]
fn the_demo_plays_through_the_builtin_strip() {
    let doc = demo_document().unwrap();
    let g = mixer_spec(&doc, &[InstrumentFeed::builtin(TargetIdx(0), 0)], &mut zero);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(
        g.spec.nodes[0],
        NodeSpec::Instrument {
            target: TargetIdx(0),
            latency: 0,
            outputs: 1,
        }
    );
    assert_eq!(g.spec.master, 1);
    assert_eq!(g.strips, vec![(1, StripId(0)), (2, StripId(1))]);
    let master = strip(&g.spec, 1);
    let synth = strip(&g.spec, 2);
    assert_eq!(synth.inputs, vec![post(0, 1.0)]);
    assert_eq!(master.inputs, vec![post(2, 1.0)]);
    assert_eq!(
        (master.gain_l, master.gain_r),
        (1.0, 1.0),
        "no pan on master"
    );
    assert!((synth.gain_l - FRAC_1_SQRT_2).abs() < 1e-6 && synth.gain_l == synth.gain_r);
    assert!(master.audible && synth.audible);
}

/// Synth (builtin strip 1) sends pre-fader at −6 dB to bus A (2); bus B (3)
/// has a ducker sidechained from the synth. Nodes: 0 instrument, 1 master,
/// 2 synth, 3 A, 4 B.
fn routed() -> Builder {
    let mut b = Builder::new();
    b.dest("Synth", "builtin:synth", 0).unwrap();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let a = b.bus("A").unwrap();
    let bus_b = b.bus("B").unwrap();
    let mut send = AuxSend::new(a);
    send.level_db = -6.020_6;
    send.pre_fader = true;
    b.mixer(MixerCmd::AddSend { strip: synth, send }).unwrap();
    let duck = b
        .insert(bus_b, PluginRef::from_legacy("clap:duck"))
        .unwrap();
    b.mixer(MixerCmd::SetSidechain {
        slot: duck,
        source: Some(synth),
    })
    .unwrap();
    b
}

#[test]
fn outputs_sends_and_sidechains_become_edges() {
    let b = routed();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    );
    assert_eq!(
        strip(&g.spec, 1).inputs,
        vec![post(2, 1.0), post(3, 1.0), post(4, 1.0)]
    );
    let a = &strip(&g.spec, 3).inputs;
    assert_eq!(a.len(), 1);
    assert_eq!((a[0].from, a[0].tap), (2, Tap::Pre));
    assert!((a[0].gain - 0.5).abs() < 1e-4);
    let duck = &strip(&g.spec, 4).inserts[0];
    assert_eq!(duck.sidechain, Some(post(2, 1.0)));
    assert_eq!(duck.instance, Some(core_model::ids::PluginInstanceId(0)));
}

#[test]
fn mute_and_solo_become_gains() {
    // Explicit mute: every edge from the synth is 0, its sidechain feed too.
    let mut b = routed();
    b.mixer(MixerCmd::SetMute {
        strip: StripId(1),
        mute: true,
    })
    .unwrap();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    );
    assert_eq!(strip(&g.spec, 1).inputs[0], post(2, 0.0));
    assert_eq!(strip(&g.spec, 3).inputs[0].gain, 0.0);
    assert_eq!(strip(&g.spec, 4).inserts[0].sidechain, Some(post(2, 0.0)));
    assert!(!strip(&g.spec, 2).audible);

    // Solo B: the synth is solo-muted, but still drives B's sidechain.
    let mut b = routed();
    b.mixer(MixerCmd::SetSolo {
        strip: StripId(3),
        solo: true,
    })
    .unwrap();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    );
    assert_eq!(
        strip(&g.spec, 1).inputs,
        vec![post(2, 0.0), post(3, 0.0), post(4, 1.0)]
    );
    assert_eq!(strip(&g.spec, 4).inserts[0].sidechain, Some(post(2, 1.0)));
    assert!(!strip(&g.spec, 3).audible && strip(&g.spec, 4).audible);

    // Solo A keeps its source (the synth, upstream through the send).
    let mut b = routed();
    b.mixer(MixerCmd::SetSolo {
        strip: StripId(2),
        solo: true,
    })
    .unwrap();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    );
    assert_eq!(
        strip(&g.spec, 1).inputs,
        vec![post(2, 1.0), post(3, 1.0), post(4, 0.0)]
    );
}

#[test]
fn faders_pans_and_disabled_sends() {
    let mut b = routed();
    b.mixer(MixerCmd::SetPan {
        strip: StripId(1),
        pan: -1.0,
    })
    .unwrap();
    b.mixer(MixerCmd::SetGain {
        strip: StripId(0),
        gain_db: -6.020_6,
    })
    .unwrap();
    b.mixer(MixerCmd::SetPan {
        strip: StripId(0),
        pan: 1.0,
    })
    .unwrap();
    let mut off = AuxSend::new(StripId(2));
    off.enabled = false;
    b.mixer(MixerCmd::EditSend {
        strip: StripId(1),
        index: 0,
        send: off,
    })
    .unwrap();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    );
    let synth = strip(&g.spec, 2);
    assert_eq!(synth.gain_l, 1.0);
    assert!(synth.gain_r.abs() < 1e-7);
    let master = strip(&g.spec, 1);
    assert!((master.gain_l - 0.5).abs() < 1e-4 && master.gain_l == master.gain_r);
    assert_eq!(strip(&g.spec, 3).inputs[0].gain, 0.0);
}

#[test]
fn insert_latencies_and_bypass_come_from_the_slots() {
    let mut b = routed();
    let eq = b
        .insert(StripId(1), PluginRef::from_legacy("clap:eq"))
        .unwrap();
    b.mixer(MixerCmd::SetBypass {
        slot: eq,
        bypass: true,
    })
    .unwrap();
    let mut lat = |s: &PluginSlot| if s.id == eq { 64 } else { 0 };
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 7)],
        &mut lat,
    );
    assert_eq!(
        g.spec.nodes[0],
        NodeSpec::Instrument {
            target: TargetIdx(0),
            latency: 7,
            outputs: 1,
        }
    );
    let ins = &strip(&g.spec, 2).inserts[0];
    assert_eq!(
        (ins.instance, ins.latency, ins.bypass),
        (Some(eq), 64, true)
    );
}

#[test]
fn missing_builtin_strip_and_silent_instrument_strips_are_reported() {
    let doc = Document::from_parts(DocumentRepr {
        settings: Settings::default(),
        instruments: vec![],
        outputs: vec![],
        media: vec![],
        sequences: vec![],
        mixer: Some(Mixer::new(StripId(0))),
        counters: Counters {
            strip: 1,
            ..Counters::default()
        },
    })
    .unwrap();
    let g = mixer_spec(&doc, &[InstrumentFeed::builtin(TargetIdx(0), 0)], &mut zero);
    assert_eq!(strip(&g.spec, 1).inputs, vec![post(0, 1.0)]);
    assert!(g.warnings[0].contains("no built-in synth strip"));

    let mut b = Builder::new();
    b.dest_kind("Pad", DestKind::plugin("au:pad"), None)
        .unwrap();
    let g = mixer_spec(b.doc(), &[], &mut zero);
    assert_eq!(
        g.warnings,
        vec!["strip \"Pad\" has no instrument".to_string()]
    );
}

#[test]
fn post_fader_sends_and_bus_outputs_become_post_edges() {
    // Synth (1) → bus A (2) by its output, post-fader send at −6 dB to bus
    // B (3); A → master. Nodes: 0 instrument, 1 master, 2 synth, 3 A, 4 B.
    let mut b = Builder::new();
    b.dest("Synth", "builtin:synth", 0).unwrap();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let a = b.bus("A").unwrap();
    let bus_b = b.bus("B").unwrap();
    b.mixer(MixerCmd::SetOutput {
        strip: synth,
        output: core_model::mixer::Output::Bus(a),
    })
    .unwrap();
    let mut send = AuxSend::new(bus_b);
    send.level_db = -6.020_6;
    b.mixer(MixerCmd::AddSend { strip: synth, send }).unwrap();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    );
    // Master hears A and B, not the synth directly.
    assert_eq!(strip(&g.spec, 1).inputs, vec![post(3, 1.0), post(4, 1.0)]);
    assert_eq!(strip(&g.spec, 3).inputs, vec![post(2, 1.0)]);
    let to_b = &strip(&g.spec, 4).inputs;
    assert_eq!(to_b.len(), 1);
    assert_eq!((to_b[0].from, to_b[0].tap), (2, Tap::Post));
    assert!((to_b[0].gain - 0.5).abs() < 1e-4);
    // Muting the synth silences its output and its post send alike.
    b.mixer(MixerCmd::SetMute {
        strip: synth,
        mute: true,
    })
    .unwrap();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    );
    assert_eq!(strip(&g.spec, 3).inputs, vec![post(2, 0.0)]);
    assert_eq!(strip(&g.spec, 4).inputs[0].gain, 0.0);
}

#[test]
fn instrument_outputs_become_out_taps() {
    let mut b = Builder::new();
    let (d, _) = b
        .plugin_dest("Kit", PluginRef::from_legacy("clap:kit"))
        .unwrap();
    for (index, name) in [(1u16, "Snare"), (3, "Ghost")] {
        b.mixer(MixerCmd::AddInstrumentOutput {
            dest: d,
            index,
            name: name.into(),
        })
        .unwrap();
    }
    // Nodes: 0 the kit (2 outputs), 1 master, 2 kit strip, 3 Snare, 4 Ghost.
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::plugin(TargetIdx(0), 0, 2, d)],
        &mut zero,
    );
    assert_eq!(
        g.spec.nodes[0],
        NodeSpec::Instrument {
            target: TargetIdx(0),
            latency: 0,
            outputs: 2,
        }
    );
    assert_eq!(strip(&g.spec, 2).inputs, vec![post(0, 1.0)]);
    assert_eq!(
        strip(&g.spec, 3).inputs,
        vec![InputSpec {
            from: 0,
            tap: Tap::Out(1),
            gain: 1.0
        }]
    );
    assert!(strip(&g.spec, 4).inputs.is_empty());
    assert_eq!(
        g.warnings,
        vec!["strip \"Ghost\" is silent: its instrument has 2 output(s)".to_string()]
    );
}

/// Plan 7b Ruling 9: the EQ is its strip's first insert spec, so it runs
/// before the inserts and its latency counts toward PDC.
#[test]
fn the_eq_slot_runs_before_the_inserts() {
    use core_engine::graph::plan;
    let mut b = routed();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let i1 = b.insert(synth, PluginRef::from_legacy("clap:i1")).unwrap();
    let i2 = b.insert(synth, PluginRef::from_legacy("clap:i2")).unwrap();
    let r = b
        .mixer(MixerCmd::SetEq {
            strip: synth,
            plugin: Some(PluginRef::from_legacy("clap:eq")),
        })
        .unwrap();
    let eq = match r.created.as_slice() {
        [core_model::ids::AnyId::Plugin(p)] => *p,
        other => panic!("{other:?}"),
    };
    let mut lat = |s: &PluginSlot| if s.id == eq { 64 } else { 0 };
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut lat,
    );
    let node = g.strips.iter().find(|(_, id)| *id == synth).unwrap().0;
    let ids: Vec<_> = strip(&g.spec, node)
        .inserts
        .iter()
        .map(|k| k.instance)
        .collect();
    assert_eq!(ids, vec![Some(eq), Some(i1), Some(i2)]);
    assert_eq!(strip(&g.spec, node).inserts[0].latency, 64);
    assert_eq!(plan(&g.spec, 96_000).unwrap().latency, 64);
    // Without the EQ, nothing has latency.
    b.mixer(MixerCmd::SetEq {
        strip: synth,
        plugin: None,
    })
    .unwrap();
    let g = mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut lat,
    );
    assert_eq!(plan(&g.spec, 96_000).unwrap().latency, 0);
}

/// A new VCA of `members` at `gain_db`.
fn vca(b: &mut Builder, members: Vec<StripId>, gain_db: f64) -> VcaId {
    let r = b
        .run(Command::Groups(GroupCmd::NewVca {
            name: "V".into(),
            colour: Swatch::Purple,
            members,
        }))
        .unwrap();
    let Some(AnyId::Vca(v)) = r.created.first().copied() else {
        panic!("no VCA: {:?}", r.created);
    };
    b.run(Command::Groups(GroupCmd::SetVcaLevel { vca: v, gain_db }))
        .unwrap();
    v
}

fn graph(b: &Builder) -> MixerGraph {
    mixer_spec(
        b.doc(),
        &[InstrumentFeed::builtin(TargetIdx(0), 0)],
        &mut zero,
    )
}

/// Spec §2a: a VCA is part of its member's fader. Nodes as `routed`, plus
/// a post-fader send from the synth (2) to B (4).
#[test]
fn vca_offset_scales_main_output_and_post_sends_not_pre() {
    let mut b = routed();
    b.mixer(MixerCmd::AddSend {
        strip: StripId(1),
        send: AuxSend::new(StripId(3)),
    })
    .unwrap();
    let plain = graph(&b);
    let v = vca(&mut b, vec![StripId(1)], -6.0);
    let g = graph(&b);
    let synth = strip(&g.spec, 2);
    let (l, r) = strip_gains(-6.0, 0.0, true);
    assert_eq!((synth.gain_l, synth.gain_r), (l, r));
    assert_eq!(strip(&plain.spec, 2).gain_l, strip_gains(0.0, 0.0, true).0);
    // The main output and the post send read after the strip's gain: their
    // own gains don't change. The pre send reads before it.
    let main = strip(&g.spec, 1).inputs[0];
    assert_eq!((main.from, main.tap, main.gain), (2, Tap::Post, 1.0));
    let post_send = *strip(&g.spec, 4)
        .inputs
        .iter()
        .find(|x| x.from == 2)
        .unwrap();
    assert_eq!(post_send.tap, Tap::Post);
    let pre_send = strip(&g.spec, 3).inputs[0];
    assert_eq!((pre_send.from, pre_send.tap), (2, Tap::Pre));
    for n in [1, 3, 4] {
        assert_eq!(
            strip(&g.spec, n).inputs,
            strip(&plain.spec, n).inputs,
            "node {n}"
        );
        assert_eq!(
            strip(&g.spec, n).gain_l,
            strip(&plain.spec, n).gain_l,
            "node {n}"
        );
    }
    // The sidechain tap is unchanged too.
    assert_eq!(strip(&g.spec, 4).inserts[0].sidechain, Some(post(2, 1.0)));
    // The controls keep the own fader and name the VCA.
    let c = g.controls.iter().find(|c| c.strip == StripId(1)).unwrap();
    assert_eq!((c.gain_db, c.vcas.clone()), (0.0, vec![v]));
    assert!(
        g.controls
            .iter()
            .filter(|c| c.strip != StripId(1))
            .all(|c| c.vcas.is_empty())
    );
    assert_eq!(
        g.vcas,
        vec![VcaControlSpec {
            vca: v,
            gain_db: -6.0,
            mute: false,
            solo: false,
        }]
    );
    // Two VCAs add up; the total stops at GAIN_MAX_DB; −∞ silences.
    let w = vca(&mut b, vec![StripId(1)], -3.0);
    assert_eq!(
        strip(&graph(&b).spec, 2).gain_l,
        strip_gains(-9.0, 0.0, true).0
    );
    b.run(Command::Groups(GroupCmd::SetVcaLevel {
        vca: v,
        gain_db: 10.0,
    }))
    .unwrap();
    b.run(Command::Groups(GroupCmd::SetVcaLevel {
        vca: w,
        gain_db: 10.0,
    }))
    .unwrap();
    assert_eq!(
        strip(&graph(&b).spec, 2).gain_l,
        strip_gains(GAIN_MAX_DB, 0.0, true).0
    );
    b.run(Command::Groups(GroupCmd::SetVcaLevel {
        vca: w,
        gain_db: GAIN_FLOOR_DB,
    }))
    .unwrap();
    assert_eq!(strip(&graph(&b).spec, 2).gain_l, 0.0);
}

/// Spec §2a: a VCA's mute mutes its members and its solo solos them, as
/// their own switches would; the members' own switches stay off.
#[test]
fn vca_mute_and_solo_in_the_graph() {
    // Muted: the synth's edges and sidechain feed are 0, as for its own mute.
    let mut b = routed();
    let v = vca(&mut b, vec![StripId(1)], 0.0);
    b.run(Command::Groups(GroupCmd::SetVcaMute { vca: v, mute: true }))
        .unwrap();
    let g = graph(&b);
    assert!(!strip(&g.spec, 2).audible);
    assert_eq!(strip(&g.spec, 1).inputs[0], post(2, 0.0));
    assert_eq!(strip(&g.spec, 3).inputs[0].gain, 0.0);
    assert_eq!(strip(&g.spec, 4).inserts[0].sidechain, Some(post(2, 0.0)));
    let c = g.controls.iter().find(|c| c.strip == StripId(1)).unwrap();
    assert!(!c.mute, "the member's own mute stays off");
    assert!(g.vcas[0].mute);
    let mut own = routed();
    own.mixer(MixerCmd::SetMute {
        strip: StripId(1),
        mute: true,
    })
    .unwrap();
    assert_eq!(g.spec, graph(&own).spec);

    // Soloed: the synth and what it reaches play; B is silenced.
    let mut b = routed();
    let v = vca(&mut b, vec![StripId(1)], 0.0);
    b.run(Command::Groups(GroupCmd::SetVcaSolo { vca: v, solo: true }))
        .unwrap();
    let g = graph(&b);
    assert!(strip(&g.spec, 2).audible && strip(&g.spec, 3).audible);
    assert!(!strip(&g.spec, 4).audible);
    assert_eq!(
        strip(&g.spec, 1).inputs,
        vec![post(2, 1.0), post(3, 1.0), post(4, 0.0)]
    );
    assert!(g.vcas[0].solo);
    let mut own = routed();
    own.mixer(MixerCmd::SetSolo {
        strip: StripId(1),
        solo: true,
    })
    .unwrap();
    assert_eq!(g.spec, graph(&own).spec);
}

/// A looper with the ID the song knows it by; no sound comes of it here.
fn looper(b: &mut Builder, strip: StripId) -> PluginInstanceId {
    let plugin = PluginRef {
        format: PluginFormat::Builtin,
        id: LOOPER_ID.into(),
        name: "Looper".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    };
    b.insert(strip, plugin).unwrap()
}

fn send_loop(b: &mut Builder, slot: PluginInstanceId, loop_: u8, output: Option<Output>) {
    let change = LoopChange::Output(output);
    b.run(Command::Looper(LooperCmd::Set {
        slot,
        loop_,
        change,
    }))
    .unwrap();
}

/// A loop with an output of its own leaves its channel at the looper: past
/// the later inserts, the fader and the pan, but not past the mute.
#[test]
fn a_routed_loop_becomes_an_insert_tap() {
    // Nodes as `routed`: 1 master, 2 synth, 3 bus A, 4 bus B.
    let (synth, a, bus_b) = (StripId(1), StripId(2), StripId(3));
    let mut b = routed();
    b.mixer(MixerCmd::SetEq {
        strip: synth,
        plugin: Some(PluginRef::from_legacy("clap:eq")),
    })
    .unwrap();
    b.insert(synth, PluginRef::from_legacy("clap:i1")).unwrap();
    let slot = looper(&mut b, synth);
    b.insert(synth, PluginRef::from_legacy("clap:i2")).unwrap();
    let plain = graph(&b);
    let tap = |port, gain| InputSpec {
        from: 2,
        tap: Tap::Insert { insert: 2, port },
        gain,
    };
    let (l, r) = pan_gains(0.0);
    let centre = l as f32;
    assert_eq!((centre, centre), (FRAC_1_SQRT_2, r as f32));
    // `node` has its inputs of `plain`, then `more`.
    let after = |g: &MixerGraph, node: usize, more: &[InputSpec]| {
        let mut want = strip(&plain.spec, node).inputs.clone();
        want.extend_from_slice(more);
        assert_eq!(strip(&g.spec, node).inputs, want, "node {node}");
    };

    // Loop 1 is unset: there is no edge for it. An empty loop has one.
    send_loop(&mut b, slot, 1, Some(Output::Bus(bus_b)));
    let g = graph(&b);
    assert_eq!(strip(&g.spec, 2), strip(&plain.spec, 2));
    after(&g, 1, &[]);
    after(&g, 3, &[]);
    after(&g, 4, &[tap(1, centre)]);

    // Both, whatever the fader and the pan are, and bypassed.
    send_loop(&mut b, slot, 0, Some(Output::Master));
    let (gain_db, pan) = (-20.0, -1.0);
    b.mixer(MixerCmd::SetGain {
        strip: synth,
        gain_db,
    })
    .unwrap();
    b.mixer(MixerCmd::SetPan { strip: synth, pan }).unwrap();
    let g = graph(&b);
    after(&g, 1, &[tap(0, centre)]);
    after(&g, 3, &[]);
    after(&g, 4, &[tap(1, centre)]);
    let mut bypassed = Builder::from_doc(b.doc().clone());
    bypassed
        .mixer(MixerCmd::SetBypass { slot, bypass: true })
        .unwrap();
    let off = graph(&bypassed);
    after(&off, 1, &[tap(0, centre)]);
    after(&off, 4, &[tap(1, centre)]);
    assert_eq!(off.spec.shape(), g.spec.shape());

    // Silent with its channel: muted, muted by a VCA, or not audible.
    let silent = |b: &Builder, what: &str| {
        let g = graph(b);
        let last = |node| *strip(&g.spec, node).inputs.last().unwrap();
        assert_eq!((last(1), last(4)), (tap(0, 0.0), tap(1, 0.0)), "{what}");
    };
    let copy = || Builder::from_doc(b.doc().clone());
    let mut muted = copy();
    muted
        .mixer(MixerCmd::SetMute {
            strip: synth,
            mute: true,
        })
        .unwrap();
    silent(&muted, "muted");
    let mut by_vca = copy();
    let v = vca(&mut by_vca, vec![synth], 0.0);
    by_vca
        .run(Command::Groups(GroupCmd::SetVcaMute { vca: v, mute: true }))
        .unwrap();
    silent(&by_vca, "muted by a VCA");
    let mut unheard = copy();
    let c = unheard.bus("C").unwrap();
    unheard
        .mixer(MixerCmd::SetSolo {
            strip: c,
            solo: true,
        })
        .unwrap();
    silent(&unheard, "another is soloed");

    // Solo the bus that only the loop goes to: the loop is heard.
    let mut solo = copy();
    solo.mixer(MixerCmd::SetSolo {
        strip: bus_b,
        solo: true,
    })
    .unwrap();
    let g = graph(&solo);
    assert_eq!(strip(&g.spec, 4).inputs.last(), Some(&tap(1, centre)));
    assert_eq!(strip(&g.spec, 2).audible, strip(&g.spec, 4).audible);

    // A VCA's level is part of the fader.
    let mut down = copy();
    vca(&mut down, vec![synth], -6.0);
    after(&graph(&down), 4, &[tap(1, centre)]);

    // Both into one bus, after the send that goes there.
    send_loop(&mut b, slot, 0, Some(Output::Bus(a)));
    send_loop(&mut b, slot, 1, Some(Output::Bus(a)));
    after(&graph(&b), 3, &[tap(0, centre), tap(1, centre)]);
    // Back on the channel, nothing is left.
    send_loop(&mut b, slot, 0, None);
    send_loop(&mut b, slot, 1, None);
    let g = graph(&b);
    for node in [1, 3, 4] {
        after(&g, node, &[]);
    }
}

/// A looper in the EQ's place is insert 0.
#[test]
fn a_looper_in_the_eq_slot_is_the_first_insert() {
    let mut b = routed();
    let slot = looper(&mut b, StripId(1));
    let looper = b.doc().plugin_slot(slot).unwrap().plugin.clone();
    b.mixer(MixerCmd::RemoveInsert { slot }).unwrap();
    b.insert(StripId(1), PluginRef::from_legacy("clap:i1"))
        .unwrap();
    let r = b.mixer(MixerCmd::SetEq {
        strip: StripId(1),
        plugin: Some(looper),
    });
    let Some(AnyId::Plugin(slot)) = r.unwrap().created.first().copied() else {
        panic!("no EQ");
    };
    send_loop(&mut b, slot, 1, Some(Output::Master));
    let g = graph(&b);
    let want = Tap::Insert { insert: 0, port: 1 };
    assert_eq!(strip(&g.spec, 1).inputs.last().unwrap().tap, want);
}
