//! The local time zone's offset from UTC at an instant.

use std::io;
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{
    DYNAMIC_TIME_ZONE_INFORMATION, FileTimeToSystemTime, GetDynamicTimeZoneInformation,
    SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx, TIME_ZONE_ID_INVALID,
};

/// Seconds from 1601-01-01 (the `FILETIME` epoch) to 1970-01-01.
const EPOCH_GAP: i64 = 11_644_473_600;
/// `FILETIME` ticks (100 ns) in a second.
const TICKS: i64 = 10_000_000;

/// The local time zone's offset east of UTC, in seconds, at `unix_secs`,
/// by the zone's rules for that date's year (summer time included; the
/// dynamic zone information keeps past years' rules).
pub fn utc_offset_at(unix_secs: i64) -> io::Result<i64> {
    let ticks = unix_secs
        .checked_add(EPOCH_GAP)
        .and_then(|s| s.checked_mul(TICKS))
        .and_then(|t| u64::try_from(t).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "time out of range"))?;
    let utc_ft = filetime(ticks);
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let mut local_ft = FILETIME::default();
    let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: each call reads and writes only the locals passed, which
    // outlive it.
    let ok = unsafe {
        GetDynamicTimeZoneInformation(&mut zone) != TIME_ZONE_ID_INVALID
            && FileTimeToSystemTime(&utc_ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTimeEx(&zone, &utc, &mut local) != 0
            && SystemTimeToFileTime(&local, &mut local_ft) != 0
    };
    if !ok {
        return Err(io::Error::last_os_error());
    }
    let local_ticks =
        (u64::from(local_ft.dwHighDateTime) << 32) | u64::from(local_ft.dwLowDateTime);
    // Whole seconds: both times are on a second.
    Ok((local_ticks as i64 - ticks as i64) / TICKS)
}

fn filetime(ticks: u64) -> FILETIME {
    FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_is_a_real_zones() {
        for t in [0, 1_700_000_000, 1_720_000_000] {
            let o = utc_offset_at(t).expect("an offset");
            assert!((-12 * 3600..=14 * 3600).contains(&o), "{o}");
            assert_eq!(o % 60, 0, "{o}");
        }
    }

    #[test]
    fn a_time_before_1601_is_refused() {
        assert!(utc_offset_at(-EPOCH_GAP - 1).is_err());
    }
}
