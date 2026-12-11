//! Real-time render workers on Windows: the waker, MMCSS promotion and the
//! core count, as `platform-linux`'s `rt.rs` is on Linux.
//!
//! A worker joins the MMCSS "Pro Audio" task once per thread (the handle
//! is kept in a thread-local) and takes `AVRT_PRIORITY_HIGH`. Workers: one
//! per performance core, less the callback's own, at most 7
//! ([`default_workers`]).

use std::collections::BTreeSet;

/// One logical processor from `GetSystemCpuSetInformation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSet {
    /// The processor group.
    pub group: u16,
    /// The core within the group (two hyper-threads share one).
    pub core: u8,
    /// Higher is faster; a hybrid CPU's efficiency cores are lower.
    pub efficiency_class: u8,
}

/// The performance cores in `sets`: the distinct `(group, core)` pairs at
/// the highest efficiency class. `None` for an empty list.
pub fn performance_cores_from(sets: &[CpuSet]) -> Option<usize> {
    let top = sets.iter().map(|s| s.efficiency_class).max()?;
    let cores: BTreeSet<(u16, u8)> = sets
        .iter()
        .filter(|s| s.efficiency_class == top)
        .map(|s| (s.group, s.core))
        .collect();
    Some(cores.len())
}

/// The spec's worker count, `min(performance cores − 1, 7)`, for `cores`
/// performance cores (None: unknown) on `parallelism` CPUs the process may
/// use: never more cores than those CPUs, and those CPUs when the cores
/// are unknown. The formula of `platform_linux::rt::workers_for`.
pub fn workers_for(cores: Option<usize>, parallelism: usize) -> usize {
    cores
        .map_or(parallelism, |c| c.min(parallelism))
        .saturating_sub(1)
        .min(7)
}

#[cfg(windows)]
pub use sys::{WindowsRtPlatform, default_workers, promote_current_thread};

#[cfg(windows)]
mod sys {
    use super::{CpuSet, performance_cores_from, workers_for};
    use core_engine::pool::{RtPlatform, RtWaker, StdPlatform};
    use std::cell::Cell;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::SystemInformation::{
        GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
    };
    use windows::Win32::System::Threading::{
        AVRT_PRIORITY_HIGH, AvSetMmThreadCharacteristicsW, AvSetMmThreadPriority,
    };
    use windows::core::w;

    /// The Windows platform for render workers. Its waker is
    /// `StdPlatform`'s (`park` and `unpark`).
    #[derive(Debug, Clone, Copy, Default)]
    pub struct WindowsRtPlatform;

    impl RtPlatform for WindowsRtPlatform {
        fn waker(&self) -> Box<dyn RtWaker> {
            StdPlatform.waker()
        }

        fn promote(&self, period_ns: u64) -> Result<(), String> {
            promote_current_thread(period_ns)
        }
    }

    thread_local! {
        /// The thread's MMCSS task handle, once it has one.
        static TASK: Cell<Option<HANDLE>> = const { Cell::new(None) };
    }

    /// Makes the calling thread part of the MMCSS "Pro Audio" task, at high
    /// priority. The task is joined once per thread; later calls only set
    /// the priority again. MMCSS schedules by its own period, so
    /// `period_ns` is not used.
    pub fn promote_current_thread(period_ns: u64) -> Result<(), String> {
        let _ = period_ns;
        let handle = match TASK.get() {
            Some(h) => h,
            None => {
                let mut index = 0u32;
                // SAFETY: the task name is NUL-terminated and `index` is a
                // writable u32 for the call.
                let h = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut index) }
                    .map_err(|e| format!("AvSetMmThreadCharacteristicsW failed ({e})"))?;
                TASK.set(Some(h));
                h
            }
        };
        // SAFETY: `handle` came from AvSetMmThreadCharacteristicsW on this
        // thread and is kept for the thread's life.
        unsafe { AvSetMmThreadPriority(handle, AVRT_PRIORITY_HIGH) }
            .map_err(|e| format!("AvSetMmThreadPriority failed ({e})"))
    }

    /// The logical processors, `None` when the call fails.
    fn cpu_sets() -> Option<Vec<CpuSet>> {
        let mut bytes = 0u32;
        // SAFETY: a null buffer of length 0 asks for the size needed.
        let _ = unsafe { GetSystemCpuSetInformation(None, 0, &mut bytes, None, None) };
        if bytes == 0 {
            return None;
        }
        // u64 units keep the records aligned.
        let mut buf = vec![0u64; usize::try_from(bytes).ok()?.div_ceil(8)];
        // SAFETY: `buf` is writable for at least `bytes` bytes.
        let ok = unsafe {
            GetSystemCpuSetInformation(
                Some(buf.as_mut_ptr().cast::<SYSTEM_CPU_SET_INFORMATION>()),
                bytes,
                &mut bytes,
                None,
                None,
            )
        };
        if !ok.as_bool() {
            return None;
        }
        let base = buf.as_ptr().cast::<u8>();
        let total = usize::try_from(bytes).ok()?;
        let mut sets = Vec::new();
        let mut at = 0usize;
        // Each record starts with its own size; type 0 is a CPU set.
        while at.checked_add(std::mem::size_of::<u32>() * 2)? <= total {
            // SAFETY: `at` is within the `total` bytes written, at a record
            // start (8-aligned: the sizes are multiples of 8).
            let rec = unsafe { &*base.add(at).cast::<SYSTEM_CPU_SET_INFORMATION>() };
            let size = usize::try_from(rec.Size).ok()?;
            if size == 0 || at.checked_add(size)? > total {
                break;
            }
            if rec.Type.0 == 0 {
                // SAFETY: a type-0 record holds the CpuSet member.
                let cs = unsafe { rec.Anonymous.CpuSet };
                sets.push(CpuSet {
                    group: cs.Group,
                    core: cs.CoreIndex,
                    efficiency_class: cs.EfficiencyClass,
                });
            }
            at += size;
        }
        Some(sets)
    }

    /// [`workers_for`] this machine and process.
    pub fn default_workers() -> usize {
        let parallelism = std::thread::available_parallelism().map_or(1, |n| n.get());
        let cores = cpu_sets().and_then(|s| performance_cores_from(&s));
        workers_for(cores, parallelism)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_promoted_thread_stays_promoted() {
            let r = std::thread::spawn(|| {
                let a = promote_current_thread(2_666_667);
                let b = promote_current_thread(2_666_667);
                (a, b)
            })
            .join()
            .unwrap();
            match r {
                (Ok(()), Ok(())) => {}
                (a, b) => {
                    let e = a.err().or(b.err()).unwrap_or_default();
                    assert!(e.contains("AvSetMm"), "{e}");
                    panic!("MMCSS refused: {e}");
                }
            }
        }

        #[test]
        fn the_worker_count_is_in_range() {
            assert!(default_workers() <= 7);
            assert!(cpu_sets().is_some_and(|s| !s.is_empty()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_cpus_count_their_fast_cores() {
        let p = |core| CpuSet {
            group: 0,
            core,
            efficiency_class: 1,
        };
        let e = |core| CpuSet {
            group: 0,
            core,
            efficiency_class: 0,
        };
        let mut sets: Vec<_> = (0..8).flat_map(|c| [p(c), p(c)]).collect();
        sets.extend((8..16).map(e));
        assert_eq!(performance_cores_from(&sets), Some(8));
        assert_eq!(
            performance_cores_from(&(0..4).map(e).collect::<Vec<_>>()),
            Some(4)
        );
        assert_eq!(performance_cores_from(&[]), None);
        assert_eq!(workers_for(Some(8), 24), 7);
        assert_eq!(workers_for(None, 4), 3);
        assert_eq!(workers_for(Some(8), 2), 1);
        assert_eq!(workers_for(None, 0), 0);
    }
}
