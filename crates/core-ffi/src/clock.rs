//! Host time and tempo for the playhead (spec §3.4, Plan Ruling 10).

use core_model::document::Document;
use core_model::ids::SeqId;
use core_model::time::{PPQ, Tick};

/// Now on the host clock in nanoseconds: the audio and MIDI clock. On
/// macOS this is CoreAudio host time, the clock of `CACurrentMediaTime` and
/// `CADisplayLink.timestamp`; on Linux `CLOCK_MONOTONIC`, the clock of
/// PipeWire's cycles and the sequencer's stamps; on Windows the
/// performance counter (QPC), the clock of WASAPI's positions and the MIDI
/// input stamps; elsewhere nanoseconds since the first call.
pub fn now_ns() -> u64 {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        crate::platform::midi::now_ns()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;
        static START: OnceLock<Instant> = OnceLock::new();
        u64::try_from(START.get_or_init(Instant::now).elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

/// Ticks per second at `tick` of `seq` through its tempo map, measured
/// over the next quarter note (30 720 at 120 BPM, also when `seq` is
/// unknown).
pub fn ticks_per_second(doc: &Document, seq: Option<SeqId>, tick: Tick) -> f64 {
    let default = 2.0 * PPQ as f64;
    let Some(s) = seq.and_then(|s| doc.sequence(s).ok()) else {
        return default;
    };
    let d = s.tempo.tick_to_seconds(tick + Tick(PPQ)) - s.tempo.tick_to_seconds(tick);
    if d.is_finite() && d > 0.0 {
        PPQ as f64 / d
    } else {
        default
    }
}

#[cfg(test)]
mod tests {
    /// The playhead, gesture stamps and MIDI share PipeWire's and the
    /// sequencer's clock: `CLOCK_MONOTONIC`, read beside it, also when this
    /// is the first call (host track H3).
    #[cfg(target_os = "linux")]
    #[test]
    fn the_clock_is_the_audio_clock() {
        let monotonic = || {
            let mut t = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: `t` is a valid timespec to write; the clock exists.
            unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
            t.tv_sec as i128 * 1_000_000_000 + t.tv_nsec as i128
        };
        for _ in 0..2 {
            let (before, now, after) = (monotonic(), super::now_ns() as i128, monotonic());
            assert!(
                now >= before - 50_000_000 && now <= after + 50_000_000,
                "now_ns {now} is not CLOCK_MONOTONIC ({before}..{after})"
            );
        }
    }

    /// The playhead, gesture stamps and MIDI share WASAPI's and the MIDI
    /// input's clock: the performance counter, read beside it, also when
    /// this is the first call (the twin of `the_clock_is_the_audio_clock`).
    #[cfg(windows)]
    #[test]
    fn the_clock_is_the_qpc_clock() {
        let qpc = || platform_windows::clock::now_ns() as i128;
        for _ in 0..2 {
            let (before, now, after) = (qpc(), super::now_ns() as i128, qpc());
            assert!(
                now >= before && now <= after,
                "now_ns {now} is not the QPC clock ({before}..{after})"
            );
        }
    }
}
