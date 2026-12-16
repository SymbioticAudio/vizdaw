//! Playback-mode MIDI effect lanes compile to their own event lists.

use core_engine::fixtures::{Builder, Q};
use core_engine::input_fx::LiveMsg;
use core_engine::schedule::{
    CompileOptions, CompileReport, Schedule, TargetKind, TargetTable, compile,
};
use core_model::command::{Command, EventCmd, LaneCmd};
use core_model::document::Document;
use core_model::ids::{LaneId, SeqId};
use core_model::input_fx::{InputFx, InputFxKind};
use core_model::lane::FxActsOn;

fn compile_all(doc: &Document, seq: SeqId) -> (Schedule, CompileReport) {
    let mut table = TargetTable::new();
    compile(
        doc,
        seq,
        &CompileOptions::new(48_000.0),
        &mut |k: &TargetKind| table.intern(k.clone()).map(Ok),
    )
    .unwrap()
}

fn transpose(bypass: bool) -> Vec<InputFx> {
    let mut fx = InputFx::new(InputFxKind::Transpose { semitones: 2 });
    fx.bypass = bypass;
    vec![fx]
}

fn set_chain(b: &mut Builder, seq: SeqId, lane: LaneId, chain: Vec<InputFx>, on: FxActsOn) {
    b.run(Command::Lane(LaneCmd::SetInputFx { seq, lane, chain }))
        .unwrap();
    b.run(Command::Lane(LaneCmd::SetFxActsOn {
        seq,
        lane,
        acts_on: on,
    }))
    .unwrap();
}

/// Lane A (playback if `fx`) and lane B (input), two notes each.
fn two_lanes(chain: Vec<InputFx>, on: FxActsOn) -> (Builder, SeqId, LaneId, LaneId) {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, a) = b.sequence("Bar", "A", Some(synth)).unwrap();
    let c = b.lane(seq, "B", Some(synth)).unwrap();
    b.notes(seq, a, &[(0, 60, 0x8000, Q / 2), (Q, 62, 0x8000, Q / 2)])
        .unwrap();
    b.notes(seq, c, &[(0, 64, 0x8000, Q / 2), (Q, 65, 0x8000, Q / 2)])
        .unwrap();
    set_chain(&mut b, seq, a, chain, on);
    (b, seq, a, c)
}

#[test]
fn playback_lane_notes_leave_the_entries() {
    let (b, seq, a, _) = two_lanes(transpose(false), FxActsOn::Playback);
    let (s, _) = compile_all(&b.finish(), seq);
    assert_eq!(s.entries.len(), 4);
    assert_eq!(s.fx_lanes.len(), 1);
    let f = &s.fx_lanes[0];
    assert_eq!(f.lane, a);
    assert_eq!(f.events.len(), 4);
    assert!(!f.silent);
    assert_eq!(f.targets.len(), 1);
    assert!(f.events.windows(2).all(|w| w[0].0 <= w[1].0));
    assert!(matches!(f.events[0].1, LiveMsg::NoteOn { pitch: 60, .. }));
    assert!(matches!(f.events[1].1, LiveMsg::NoteOff { pitch: 60, .. }));
    assert_eq!(f.cursor_at(0), 0);
    assert_eq!(f.cursor_at(f.events[2].0), 2);
    assert_eq!(f.cursor_at(u64::MAX), 4);
}

#[test]
fn overridden_events_stay_in_entries() {
    let (mut b, seq, a, _) = two_lanes(transpose(false), FxActsOn::Playback);
    let ev = b.notes(seq, a, &[(2 * Q, 67, 0x8000, Q / 2)]).unwrap();
    let ev2 = b.notes(seq, a, &[(3 * Q, 69, 0x8000, Q / 2)]).unwrap();
    b.run(Command::Event(EventCmd::SetGroupChannel {
        events: ev,
        group_channel: Some((0, 5)),
    }))
    .unwrap();
    let other = b.dest("Other", "builtin:synth", 1).unwrap();
    b.run(Command::Event(EventCmd::SetDest {
        events: ev2,
        dest: Some(other),
    }))
    .unwrap();
    let (s, _) = compile_all(&b.finish(), seq);
    assert_eq!(s.fx_lanes[0].events.len(), 4);
    assert_eq!(s.entries.len(), 4 + 4);
}

#[test]
fn an_input_lane_compiles_as_before() {
    let (b, seq, _, _) = two_lanes(transpose(false), FxActsOn::Input);
    let (with, _) = compile_all(&b.finish(), seq);
    let (b, seq, _, _) = two_lanes(Vec::new(), FxActsOn::Input);
    let (without, _) = compile_all(&b.finish(), seq);
    assert_eq!(with.entries, without.entries);
    assert!(with.fx_lanes.is_empty());
}

#[test]
fn a_muted_or_soloed_out_lane_compiles_silent() {
    // Muted.
    let (mut b, seq, a, _) = two_lanes(transpose(false), FxActsOn::Playback);
    b.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane: a,
        mute: Some(true),
        solo: None,
        arm: None,
    }))
    .unwrap();
    let (s, _) = compile_all(&b.finish(), seq);
    assert_eq!(s.fx_lanes.len(), 1);
    assert!(s.fx_lanes[0].silent);
    assert!(s.fx_lanes[0].events.is_empty());
    assert_eq!(s.entries.len(), 4);

    // Soloed out: the other lane is soloed.
    let (mut b, seq, a, c) = two_lanes(transpose(false), FxActsOn::Playback);
    b.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane: c,
        mute: None,
        solo: Some(true),
        arm: None,
    }))
    .unwrap();
    let (s, _) = compile_all(&b.finish(), seq);
    assert_eq!(s.fx_lanes.len(), 1);
    assert_eq!(s.fx_lanes[0].lane, a);
    assert!(s.fx_lanes[0].silent);
    assert!(s.fx_lanes[0].events.is_empty());
    assert_eq!(s.entries.len(), 4);
}

#[test]
fn a_bypassed_only_chain_compiles_as_input() {
    let (b, seq, _, _) = two_lanes(transpose(true), FxActsOn::Playback);
    let (s, _) = compile_all(&b.finish(), seq);
    assert!(s.fx_lanes.is_empty());
    assert_eq!(s.entries.len(), 8);
}

#[test]
fn nested_notes_on_another_dest_stay_dry() {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let other = b.dest("Other", "builtin:synth", 1).unwrap();
    let (inner, il) = b.sequence("Inner", "I", Some(other)).unwrap();
    b.notes(inner, il, &[(0, 70, 0x8000, Q / 2)]).unwrap();
    let il2 = b.lane(inner, "I2", Some(synth)).unwrap();
    b.notes(inner, il2, &[(Q, 72, 0x8000, Q / 2)]).unwrap();
    let (seq, a) = b.sequence("Bar", "A", Some(synth)).unwrap();
    b.reference(seq, a, 0, inner, 1, 0).unwrap();
    set_chain(&mut b, seq, a, transpose(false), FxActsOn::Playback);
    let (s, _) = compile_all(&b.finish(), seq);
    // The note on the other destination plays dry; the same-dest note
    // goes to the chain.
    assert_eq!(s.entries.len(), 2);
    assert_eq!(s.fx_lanes[0].events.len(), 2);
    assert!(matches!(
        s.fx_lanes[0].events[0].1,
        LiveMsg::NoteOn { pitch: 72, .. }
    ));
}
