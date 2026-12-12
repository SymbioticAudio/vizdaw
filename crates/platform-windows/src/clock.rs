//! The clock WASAPI reports in: `QueryPerformanceCounter`, in nanoseconds.

/// `ticks` of a counter running at `freq` Hz, in nanoseconds. Goes through
/// `u128`; saturates at `u64::MAX`. A `freq` of 0 gives 0.
pub fn qpc_ns(ticks: u64, freq: u64) -> u64 {
    if freq == 0 {
        return 0;
    }
    let ns = u128::from(ticks) * 1_000_000_000 / u128::from(freq);
    u64::try_from(ns).unwrap_or(u64::MAX)
}

/// `hns` units of 100 ns (what `IAudioClock::GetPosition` and WASAPI
/// periods use) in nanoseconds, saturating.
pub fn hns_to_ns(hns: u64) -> u64 {
    hns.saturating_mul(100)
}

/// Now on the performance counter, in nanoseconds: the clock
/// `IAudioClock::GetPosition` reports in (as 100 ns units). 0 if the
/// counter cannot be read (never on Windows XP and later).
#[cfg(windows)]
pub fn now_ns() -> u64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut ticks, mut freq) = (0i64, 0i64);
    // SAFETY: both pointers are to live, writable i64s.
    let ok = unsafe { QueryPerformanceFrequency(&mut freq) }.is_ok()
        // SAFETY: as above.
        && unsafe { QueryPerformanceCounter(&mut ticks) }.is_ok();
    if !ok {
        return 0;
    }
    qpc_ns(
        u64::try_from(ticks).unwrap_or(0),
        u64::try_from(freq).unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qpc_converts_without_overflow() {
        assert_eq!(qpc_ns(10_000_000, 10_000_000), 1_000_000_000);
        assert_eq!(qpc_ns(3, 3), 1_000_000_000);
        assert!(qpc_ns(u64::MAX / 2, 10_000_000) > 0);
        assert_eq!(qpc_ns(u64::MAX, 1), u64::MAX);
        assert_eq!(qpc_ns(5, 0), 0);
        assert_eq!(hns_to_ns(12), 1_200);
        assert_eq!(hns_to_ns(u64::MAX), u64::MAX);
    }

    #[cfg(windows)]
    #[test]
    fn now_is_the_qpc_clock() {
        use windows::Win32::System::Performance::{
            QueryPerformanceCounter, QueryPerformanceFrequency,
        };
        let read = || {
            let (mut t, mut f) = (0i64, 0i64);
            // SAFETY: both pointers are to live, writable i64s.
            unsafe {
                QueryPerformanceFrequency(&mut f).unwrap();
                QueryPerformanceCounter(&mut t).unwrap();
            }
            qpc_ns(t as u64, f as u64)
        };
        for _ in 0..2 {
            let before = read();
            let now = now_ns();
            let after = read();
            assert!(before <= now && now <= after, "{before} {now} {after}");
        }
    }
}
