//! The clock that PipeWire's cycles, the sequencer's stamps and the engine
//! share.

/// `CLOCK_MONOTONIC` now, in nanoseconds. // RT
pub fn now_ns() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec to write, and the clock always exists.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    nanoseconds(t)
}

/// Both parts are 0 or more: the clock counts from the start of the system.
fn nanoseconds(t: libc::timespec) -> u64 {
    (t.tv_sec as u64) * 1_000_000_000 + t.tv_nsec as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn the_clock_counts_nanoseconds() {
        let (wall, start) = (Instant::now(), now_ns());
        std::thread::sleep(Duration::from_millis(20));
        let passed = now_ns() - start;
        let wall = wall.elapsed().as_nanos() as u64;
        assert!(passed >= 19_000_000, "{passed}");
        assert!(passed <= wall + 1_000_000, "{passed} of {wall}");
        let t = libc::timespec {
            tv_sec: 2,
            tv_nsec: 5,
        };
        assert_eq!(nanoseconds(t), 2_000_000_005);
    }
}
