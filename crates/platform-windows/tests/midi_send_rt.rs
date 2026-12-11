//! Sending MIDI never allocates or frees: the counting allocator is armed
//! around 1 000 `LaneIn::send` calls, some of them SysEx, some refused by
//! a full ring.

use core_engine::backend::MidiOut;
use core_engine::rt_check::{self, CountingAlloc};
use platform_windows::winmm::outbox::{MIDI_RING_CAPACITY, Wire, lane};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

/// A wire that takes everything.
struct Sink(usize);

impl Wire for Sink {
    fn short(&mut self, _: u32) -> bool {
        self.0 += 1;
        true
    }

    fn long(&mut self, _: &[u8]) -> bool {
        self.0 += 1;
        true
    }
}

#[test]
fn sending_never_allocates() {
    // The counter works: one allocation and one free.
    let before = rt_check::count();
    rt_check::arm();
    drop(Vec::<u8>::with_capacity(10));
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 2);

    // Half the size: 2 600 packets do not fit, and the last are refused.
    let (mut tx, mut rx) = lane(MIDI_RING_CAPACITY / 2);
    let sysex: Vec<u8> = [0xF0]
        .into_iter()
        .chain((0..100).map(|i| i as u8))
        .chain([0xF7])
        .collect();
    let mut taken = 0;
    let before = rt_check::count();
    rt_check::arm();
    for i in 0..1_000u32 {
        let t = u64::from(i) * 1_000;
        let ok = match i % 10 {
            3 => tx.send(t, &sysex),
            7 => tx.send(t, &[0xC0, (i % 128) as u8]),
            _ => tx.send(t, &[0x90, (i % 128) as u8, 100]),
        };
        taken += usize::from(ok);
    }
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 0);
    // 900 short messages and 100 SysEx of 17 pieces: some were refused.
    assert!(taken < 1_000, "{taken}");
    let mut wire = Sink(0);
    assert_eq!(rx.drain(u64::MAX, &mut wire), taken);
    assert_eq!(wire.0, taken);
}
