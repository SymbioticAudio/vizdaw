//! What a shared-mode stream asks Windows for: the period it runs at, and
//! whether Windows converts the rate. Plain numbers, no COM.

use core_engine::backend::AudioConfig;

/// `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`.
const EVENTCALLBACK: u32 = 0x0004_0000;
/// `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`.
const AUTOCONVERTPCM: u32 = 0x8000_0000;
/// `AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`.
const SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;

/// The periods the engine allows at the mix rate, in frames, as
/// `IAudioClient3::GetSharedModeEnginePeriod` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Periods {
    /// The engine's usual period.
    pub default_frames: u32,
    /// The step: a period is a multiple of it.
    pub fundamental_frames: u32,
    /// The shortest period.
    pub min_frames: u32,
    /// The longest period.
    pub max_frames: u32,
}

/// How the stream is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    /// At the mix rate, with a period of our own (`InitializeSharedAudioStream`).
    LowLatency {
        /// The period.
        period_frames: u32,
    },
    /// Windows converts the rate (`Initialize`).
    Converting {
        /// The buffer's length in 100 ns units.
        buffer_hns: i64,
    },
}

/// The rate to open at: the config's, rounded, else the mix rate.
pub fn asked_rate(cfg: &AudioConfig, mix_rate: u32) -> u32 {
    match cfg.sample_rate {
        Some(rate) if rate >= 1.0 => rate.round() as u32,
        _ => mix_rate,
    }
}

/// `frames` at `rate`, in 100 ns units, rounded up.
fn hns(frames: u32, rate: u32) -> i64 {
    let rate = u64::from(rate.max(1));
    let units = (u64::from(frames) * 10_000_000).div_ceil(rate);
    i64::try_from(units).unwrap_or(i64::MAX)
}

/// How to open a stream at `asked` on a device that mixes at `mix_rate`.
pub fn stream_plan(
    asked: u32,
    mix_rate: u32,
    requested: Option<u32>,
    periods: Periods,
    has_client3: bool,
) -> Client {
    if asked == mix_rate && has_client3 {
        let step = periods.fundamental_frames.max(1);
        let wanted = requested.unwrap_or(periods.default_frames);
        let rounded = wanted.div_ceil(step).saturating_mul(step);
        let (min, max) = (
            periods.min_frames,
            periods.max_frames.max(periods.min_frames),
        );
        return Client::LowLatency {
            period_frames: rounded.clamp(min, max),
        };
    }
    let own = requested.map_or(0, |frames| hns(frames, asked));
    let engine = hns(periods.default_frames.saturating_mul(2), mix_rate);
    Client::Converting {
        buffer_hns: own.max(engine),
    }
}

/// The `AUDCLNT_STREAMFLAGS` the stream is initialised with.
pub fn stream_flags(client: &Client) -> u32 {
    match client {
        Client::LowLatency { .. } => EVENTCALLBACK,
        Client::Converting { .. } => EVENTCALLBACK | AUTOCONVERTPCM | SRC_DEFAULT_QUALITY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Periods = Periods {
        default_frames: 480,
        fundamental_frames: 48,
        min_frames: 144,
        max_frames: 480,
    };

    fn cfg_at(rate: f64) -> AudioConfig {
        AudioConfig {
            sample_rate: Some(rate),
            ..AudioConfig::default()
        }
    }

    #[test]
    fn low_latency_when_the_rates_match() {
        let period = |req| match stream_plan(48_000, 48_000, req, P, true) {
            Client::LowLatency { period_frames } => period_frames,
            other => panic!("{other:?}"),
        };
        assert_eq!(period(Some(128)), 144);
        assert_eq!(period(Some(256)), 288);
        assert_eq!(period(Some(1024)), 480);
        assert_eq!(period(None), 480);
        assert!(matches!(
            stream_plan(48_000, 48_000, Some(128), P, false),
            Client::Converting { .. }
        ));
    }

    #[test]
    fn conversion_when_the_rates_differ() {
        assert_eq!(
            stream_plan(44_100, 48_000, Some(256), P, true),
            Client::Converting {
                buffer_hns: 200_000
            }
        );
        assert_eq!(
            stream_plan(44_100, 48_000, Some(1024), P, true),
            Client::Converting {
                buffer_hns: 232_200
            }
        );
    }

    #[test]
    fn the_stream_flags_ask_windows_to_convert() {
        let converting = Client::Converting { buffer_hns: 1 };
        assert_eq!(stream_flags(&converting), 0x8804_0000);
        let low = Client::LowLatency { period_frames: 1 };
        assert_eq!(stream_flags(&low), 0x0004_0000);
    }

    #[test]
    fn asked_rate_wins_over_the_mix_rate() {
        assert_eq!(asked_rate(&cfg_at(44_100.0), 48_000), 44_100);
        assert_eq!(asked_rate(&AudioConfig::default(), 48_000), 48_000);
        assert_eq!(asked_rate(&cfg_at(0.4), 48_000), 48_000);
    }
}
