//! Meter feed for the spike: the engine's own `MeterCell` (atomics, read and
//! cleared by the UI thread each frame; no locks, no allocation).
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use core_engine::render::MeterCell;

#[derive(Clone)]
pub struct MeterFeed {
    pub cells: Arc<[MeterCell]>,
    stop: Arc<AtomicBool>,
}

impl MeterFeed {
    pub fn with_cells(n: usize) -> MeterFeed {
        MeterFeed {
            cells: (0..n).map(|_| MeterCell::default()).collect(),
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    /// A background thread writing peaks at 1 kHz, like a render thread.
    pub fn start_fake_engine(n: usize) -> MeterFeed {
        let feed = MeterFeed::with_cells(n);
        let (cells, stop) = (feed.cells.clone(), feed.stop.clone());
        std::thread::spawn(move || {
            let mut t = 0u64;
            while !stop.load(Ordering::Relaxed) {
                for (i, c) in cells.iter().enumerate() {
                    let phase = (t as f32 / 400.0) + i as f32 * 0.37;
                    let v = 0.5 + 0.45 * phase.sin();
                    c.hold(v, v * 0.9);
                }
                t += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        feed
    }

    /// Peaks since the last read (read-and-clear).
    pub fn read(&self, i: usize) -> (f32, f32) {
        self.cells[i].take()
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
}

impl Drop for MeterFeed {
    fn drop(&mut self) {
        if Arc::strong_count(&self.stop) <= 2 {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}
