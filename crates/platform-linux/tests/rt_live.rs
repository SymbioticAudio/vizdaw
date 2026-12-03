//! Render workers' core count (every build) and real-time promotion (the
//! box). The live tests make only their own threads real time, by the
//! process's limits or through rtkit for this process alone, and hand each
//! thread back to `SCHED_OTHER` before it ends. Skipped without
//! `VIZDAW_LIVE_RT=1`; with it, a refusal is a failure.
//!
//! `a_thread_gets_fifo_by_limits` needs an `RLIMIT_RTPRIO` above 60 (the
//! audio group's 95). `a_thread_gets_fifo_by_rtkit` needs none: run it as
//! `(ulimit -r 0; VIZDAW_LIVE_RT=1 cargo test -p platform-linux --test
//! rt_live -- a_thread_gets_fifo_by_rtkit)`.

#[cfg(target_os = "linux")]
use platform_linux::rt::default_workers;
use platform_linux::rt::performance_cores_at;
use std::fs;
use std::path::Path;

/// `cpu<n>/topology` with its package and core, under `sys`.
fn cpu(sys: &Path, n: u32, package: i32, core: u32) {
    let topology = sys.join(format!("devices/system/cpu/cpu{n}/topology"));
    fs::create_dir_all(&topology).unwrap();
    fs::write(topology.join("physical_package_id"), format!("{package}\n")).unwrap();
    fs::write(topology.join("core_id"), format!("{core}\n")).unwrap();
}

#[test]
fn cores_are_counted_once_per_pair_of_threads() {
    let sys = tempfile::tempdir().unwrap();
    // 8 CPUs: 4 cores of two threads each (siblings n and n + 4).
    for n in 0..8 {
        cpu(sys.path(), n, 0, n % 4);
    }
    // Other entries of the folder are not CPUs.
    fs::create_dir_all(sys.path().join("devices/system/cpu/cpufreq")).unwrap();
    fs::write(sys.path().join("devices/system/cpu/online"), "0-7\n").unwrap();
    assert_eq!(performance_cores_at(sys.path()), 4);
    // The same core number in a second package is another core.
    for n in 8..12 {
        cpu(sys.path(), n, 1, n % 4);
    }
    assert_eq!(performance_cores_at(sys.path()), 8);
}

#[test]
fn a_hybrid_cpu_counts_its_fast_cores() {
    let sys = tempfile::tempdir().unwrap();
    // Fast cores 0, 4 and 8: CPUs 0-1, 2-3 and 8-9 (only 8 listed).
    for (n, core) in [(0, 0), (1, 0), (2, 4), (3, 4), (8, 8), (9, 8)] {
        cpu(sys.path(), n, 0, core);
    }
    // Four efficient cores of one thread each.
    for n in 4..8 {
        cpu(sys.path(), n, 0, 12 + n);
    }
    fs::create_dir_all(sys.path().join("devices/cpu_core")).unwrap();
    fs::write(sys.path().join("devices/cpu_core/cpus"), "0-3,8\n").unwrap();
    assert_eq!(performance_cores_at(sys.path()), 3);
}

#[test]
fn an_empty_sys_is_one_core() {
    let sys = tempfile::tempdir().unwrap();
    assert_eq!(performance_cores_at(&sys.path().join("missing")), 1);
    assert_eq!(performance_cores_at(sys.path()), 1);
    fs::create_dir_all(sys.path().join("devices/system/cpu/cpu0")).unwrap();
    assert_eq!(performance_cores_at(sys.path()), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn this_machine_has_a_core_count() {
    let cores = performance_cores_at(Path::new("/sys"));
    println!("{cores} performance cores, {} workers", default_workers());
    assert!(cores >= 1);
    assert_eq!(default_workers(), (cores - 1).min(7));
}

#[cfg(target_os = "linux")]
mod live {
    use core_engine::graph::exec::{Graph, InsertInit, Runner};
    use core_engine::graph::{
        GraphSpec, InputSpec, InsertSpec, NodeSpec, StripSpec, Tap, TestMode, TestNode, plan,
    };
    use core_engine::pool::{RtEnv, RtPlatform};
    use platform_linux::rt::{LinuxRtPlatform, promote_current_thread};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// The lock, when the live tests run.
    fn live() -> Option<MutexGuard<'static, ()>> {
        if std::env::var("VIZDAW_LIVE_RT").as_deref() != Ok("1") {
            println!("skipped: VIZDAW_LIVE_RT=1 makes test threads real time");
            return None;
        }
        Some(ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// This process's `RLIMIT_RTPRIO` (soft), `u64::MAX` for none.
    fn rtprio_limit() -> u64 {
        let mut l = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `l` is a valid rlimit to write.
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_RTPRIO, &mut l) }, 0);
        l.rlim_cur
    }

    /// The calling thread's policy (without the reset-on-fork flag), the
    /// flag, and its priority.
    fn scheduling() -> (i32, bool, i32) {
        // SAFETY: 0 is the calling thread.
        let policy = unsafe { libc::sched_getscheduler(0) };
        assert!(policy >= 0);
        let mut p = libc::sched_param { sched_priority: -1 };
        // SAFETY: `p` is a valid sched_param to write.
        assert_eq!(unsafe { libc::sched_getparam(0, &mut p) }, 0);
        let reset = policy & libc::SCHED_RESET_ON_FORK != 0;
        (policy & !libc::SCHED_RESET_ON_FORK, reset, p.sched_priority)
    }

    /// Hands the calling thread back to `SCHED_OTHER`. The reset-on-fork
    /// flag stays: only a privileged thread may clear it.
    fn back_to_other() {
        let p = libc::sched_param { sched_priority: 0 };
        let policy = libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK;
        // SAFETY: 0 is the calling thread; `p` is a valid sched_param.
        assert_eq!(unsafe { libc::sched_setscheduler(0, policy, &p) }, 0);
        assert_eq!(scheduling().0, libc::SCHED_OTHER);
    }

    /// Promotes a new thread, returns what it got and how long it took, and
    /// hands the thread back before it ends.
    fn promoted() -> (Result<(), String>, (i32, bool, i32), Duration) {
        std::thread::spawn(|| {
            let start = Instant::now();
            let r = promote_current_thread(10_666_667);
            let took = start.elapsed();
            let got = scheduling();
            if got.0 != libc::SCHED_OTHER {
                back_to_other();
            }
            (r, got, took)
        })
        .join()
        .unwrap()
    }

    #[test]
    fn a_thread_gets_fifo_by_limits() {
        let Some(_one) = live() else { return };
        let limit = rtprio_limit();
        assert!(
            limit > 60,
            "RLIMIT_RTPRIO is {limit}: this test needs more than 60 (`ulimit -r`)"
        );
        let (r, (policy, reset, priority), _) = promoted();
        assert_eq!(r, Ok(()));
        assert_eq!(policy, libc::SCHED_FIFO);
        assert!(reset, "SCHED_RESET_ON_FORK");
        assert_eq!(priority, 60);
        // A thread already promoted is left as it is.
        let again = std::thread::spawn(|| {
            promote_current_thread(10_666_667).unwrap();
            let r = promote_current_thread(2_666_667);
            let got = scheduling();
            back_to_other();
            (r, got)
        })
        .join()
        .unwrap();
        assert_eq!(again, (Ok(()), (libc::SCHED_FIFO, true, 60)));
    }

    #[test]
    fn a_thread_gets_fifo_by_rtkit() {
        let Some(_one) = live() else { return };
        let limit = rtprio_limit();
        if limit != 0 {
            println!("skipped: RLIMIT_RTPRIO is {limit}; run under `ulimit -r 0` for rtkit");
            return;
        }
        let (r, (policy, reset, priority), took) = promoted();
        println!("rtkit: {r:?}, policy {policy}, priority {priority}, in {took:?}");
        assert_eq!(r, Ok(()), "rtkit's answer");
        // rtkit gives SCHED_RR (with reset on fork); our own call FIFO.
        assert!(
            policy == libc::SCHED_RR || policy == libc::SCHED_FIFO,
            "policy {policy}"
        );
        assert!(reset, "SCHED_RESET_ON_FORK");
        assert!((1..=60).contains(&priority), "priority {priority}");
        // RLIMIT_RTTIME was lowered for rtkit, so it is finite now.
        let mut l = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `l` is a valid rlimit to write.
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_RTTIME, &mut l) }, 0);
        assert!(
            l.rlim_max != libc::RLIM_INFINITY,
            "RLIMIT_RTTIME {}",
            l.rlim_max
        );
        println!("RLIMIT_RTTIME {} / {} µs", l.rlim_cur, l.rlim_max);
        // The next thread uses the answer: it asks for itself, quickly.
        let (r, (policy2, _, priority2), took2) = promoted();
        assert_eq!(r, Ok(()));
        assert_eq!((policy2, priority2), (policy, priority));
        assert!(took2 < Duration::from_secs(1), "{took2:?}");
    }

    fn noise_graph() -> Graph {
        let mut spec = GraphSpec {
            nodes: Vec::new(),
            master: 4,
        };
        for i in 0..4 {
            let mut s = StripSpec::new(None);
            s.inserts.push(InsertSpec {
                instance: None,
                latency: 10 * i,
                bypass: false,
                sidechain: None,
            });
            spec.nodes.push(NodeSpec::Strip(s));
        }
        let mut m = StripSpec::new(None);
        m.inputs = (0..4)
            .map(|from| InputSpec {
                from,
                tap: Tap::Post,
                gain: 0.5,
            })
            .collect();
        spec.nodes.push(NodeSpec::Strip(m));
        let p = plan(&spec, 96_000).unwrap();
        Graph::build(&spec, &p, 512, |idx, ins| {
            InsertInit::Fresh(Box::new(TestNode::new(
                TestMode::Noise {
                    seed: idx as u32 + 1,
                    level: 0.25,
                },
                ins.latency,
            )))
        })
    }

    #[test]
    fn linux_platform_workers_render_like_serial() {
        let Some(_one) = live() else { return };
        let (want, _) = Runner::serial(noise_graph()).render(48_000, &[512]);
        let mut r = Runner::parallel(noise_graph(), 4, Arc::new(LinuxRtPlatform)).unwrap();
        r.set_env(RtEnv {
            period_ns: 10_666_667,
            workgroup: None,
        });
        let (got, _) = r.render(48_000, &[256, 512, 64]);
        assert_eq!(
            got.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            want.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
        assert!(r.shared().take_faults().is_empty());
        // The workers end with the runner; their scheduling goes with them.
        drop(r);
        // The platform's waker is the portable one.
        let w = LinuxRtPlatform.waker();
        w.wake(1);
        w.wait();
    }
}
