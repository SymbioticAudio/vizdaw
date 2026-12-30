//! Telling a plug-in that keeps time by the song about each block never
//! allocates: blocks cut at a short loop's end, Locates and a meter change.

use core_engine::backend::{AudioBackend, BlockInfo, StereoBuf};
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::{EffectNode, InsertFactory, ProcessStatus, TestInserts};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::rt_check::{self, CountingAlloc};
use core_model::command::{Command, SequenceCmd};
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::mixer::PluginSlot;
use core_model::time::Tick;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

/// Counts the wraps it is told of.
struct Wraps(Arc<AtomicU64>);

impl EffectNode for Wraps {
    fn latency(&self) -> u32 {
        0
    }
    fn process(&mut self, _: u32, _: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
    fn needs_exact_wraps(&self) -> bool {
        true
    }
    fn process_block(
        &mut self,
        _: u32,
        _: &mut StereoBuf,
        _: Option<&StereoBuf>,
        info: &BlockInfo,
    ) -> ProcessStatus {
        self.0.fetch_add(u64::from(info.wrapped), Ordering::Relaxed);
        ProcessStatus::Ok
    }
}

struct Factory(Arc<AtomicU64>);

impl InsertFactory for Factory {
    fn make(&mut self, _: &PluginSlot, _: f64, _: u32) -> Result<Box<dyn EffectNode>, String> {
        Ok(Box::new(Wraps(Arc::clone(&self.0))))
    }
}

#[test]
fn block_facts_never_allocate() {
    let mut b = Builder::new();
    let (seq, _) = b.sequence("Song", "Track", None).unwrap();
    let entry = |tick, num, den| MeterEntry {
        tick: Tick(tick),
        meter: Meter { num, den },
        key: KeySig::default(),
    };
    let meter = MeterMap::new(vec![entry(0, 4, 4), entry(4 * Q, 3, 8)]).unwrap();
    b.run(Command::Sequence(SequenceCmd::SetMeter { seq, meter }))
        .unwrap();
    let bus = b.bus("Bus").unwrap();
    b.insert(bus, TestInserts::plugin("wraps")).unwrap();
    let doc = b.finish();
    let wraps = Arc::new(AtomicU64::new(0));
    let cfg = EngineConfig::new(48_000.0);
    let (mut engine, renderer) = Engine::new(cfg, Box::new(OfflineSinks::new(64))).unwrap();
    engine.set_insert_factory(Box::new(Factory(Arc::clone(&wraps))));
    engine.load(&doc, seq).unwrap();
    let mut out = OfflineBackend::new(48_000.0, 512);
    out.start(renderer).unwrap();
    out.reserve(1024);
    // Around the meter change, at frame 96 000.
    engine.set_loop_range(Some((95_700, 96_300))).unwrap();
    engine.locate_frame(95_700).unwrap();
    engine.play().unwrap();
    let before = rt_check::count();
    for i in 0..1_000u32 {
        if i % 100 == 50 {
            engine.locate_frame(95_000 + u64::from(i)).unwrap();
        }
        rt_check::arm();
        out.block(1 + (i * 37) % 1024);
        rt_check::disarm();
    }
    assert_eq!(rt_check::count() - before, 0);
    assert!(wraps.load(Ordering::Relaxed) > 500);
    drop(out.stop().unwrap());
}
