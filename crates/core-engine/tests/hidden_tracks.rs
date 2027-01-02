//! Hide and lock Task 3: hiding a track changes nothing that is heard.

use core_engine::backend::AudioBackend;
use core_engine::bounce::{BounceSpec, StemPoint, bounce};
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, demo_document};
use core_engine::offline::{EventLog, OfflineBackend, OfflineSinks};
use core_model::command::{Command, LaneCmd};
use core_model::document::Document;
use core_model::ids::SeqId;
use core_model::query::seq_length;
use core_model::time::Tick;
use std::sync::atomic::AtomicBool;

const SR: f64 = 48_000.0;
const BLOCK: u32 = 512;

/// `doc` with every track of every sequence hidden.
fn all_hidden(doc: &Document) -> Document {
    let mut b = Builder::from_doc(doc.clone());
    for s in doc.sequences().values() {
        b.run(Command::Lane(LaneCmd::SetHidden {
            seq: s.id,
            lanes: s.lanes.iter().map(|l| l.id).collect(),
            hidden: true,
        }))
        .unwrap();
    }
    let d = b.finish();
    let mut lanes = d.sequences().values().flat_map(|s| s.lanes.iter());
    assert!(lanes.all(|l| l.hidden));
    d
}

fn song(doc: &Document) -> SeqId {
    find_sequence(doc, "Song").unwrap()
}

/// `doc`'s song in an engine whose built-in synth sounds a test tone.
fn rig(doc: &Document) -> (Engine, OfflineBackend, EventLog) {
    let sinks = OfflineSinks::new(100_000).with_tone();
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(SR), Box::new(sinks)).unwrap();
    engine.load(doc, song(doc)).unwrap();
    let mut out = OfflineBackend::new(SR, BLOCK);
    out.start(renderer).unwrap();
    out.reserve(4096);
    (engine, out, log)
}

/// What playing the song to its end sounds like, left then right, and the
/// messages its instruments get.
fn played(doc: &Document) -> (Vec<f32>, Vec<f32>, String) {
    let (mut engine, mut out, log) = rig(doc);
    let end = engine.tick_frame(seq_length(doc, song(doc)).unwrap());
    engine.play().unwrap();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while (left.len() as u64) < end {
        out.block(BLOCK);
        let (l, r) = out.output(BLOCK);
        left.extend_from_slice(l);
        right.extend_from_slice(r);
    }
    (left, right, log.drain_text())
}

/// The song's bounce, left then right.
fn bounced(doc: &Document) -> (Vec<f32>, Vec<f32>) {
    let (mut engine, mut out, _) = rig(doc);
    let spec = BounceSpec {
        mix: true,
        stems: vec![],
        stem_point: StemPoint::Post,
        heard_stems: vec![],
        start: Tick::ZERO,
        end: seq_length(doc, song(doc)).unwrap(),
        tail_cap: 48_000,
        to_cap: false,
    };
    let (mut left, mut right) = (Vec::new(), Vec::new());
    bounce(
        &mut engine,
        &mut out,
        &spec,
        BLOCK,
        &mut |_, l, r| {
            left.extend_from_slice(l);
            right.extend_from_slice(r);
            Ok(())
        },
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    (left, right)
}

#[test]
fn a_hidden_track_plays_and_bounces() {
    let shown = demo_document().unwrap();
    let hidden = all_hidden(&shown);
    let (a, b) = (played(&shown), played(&hidden));
    assert!(a.0.iter().any(|x| *x != 0.0), "the song sounds");
    assert!(!a.2.is_empty(), "the instruments get notes");
    assert!(a == b, "hidden tracks play as shown ones do");
    let (a, b) = (bounced(&shown), bounced(&hidden));
    assert!(a.0.iter().any(|x| *x != 0.0), "the bounce sounds");
    assert!(a == b, "hidden tracks are in the bounce");
}
