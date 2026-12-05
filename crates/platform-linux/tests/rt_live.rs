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
use platform_linux::rt::{performance_cores_at, workers_for};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// `cpu<n>/topology` with its package and core, under `sys`.
fn cpu(sys: &Path, n: u32, package: i32, core: u32) {
    let topology = sys.join(format!("devices/system/cpu/cpu{n}/topology"));
    fs::create_dir_all(&topology).unwrap();
    fs::write(topology.join("physical_package_id"), format!("{package}\n")).unwrap();
    fs::write(topology.join("core_id"), format!("{core}\n")).unwrap();
}

/// No filter: every CPU may be used.
fn any() -> BTreeSet<u32> {
    BTreeSet::new()
}

fn only(cpus: &[u32]) -> BTreeSet<u32> {
    cpus.iter().copied().collect()
}

/// 8 CPUs: 4 cores of two threads each (siblings n and n + 4).
fn four_cores(sys: &Path) {
    for n in 0..8 {
        cpu(sys, n, 0, n % 4);
    }
}

/// Fast cores 0, 4 and 8 (CPUs 0-1, 2-3 and 8-9, only 8 listed) and four
/// efficient cores of one thread each (CPUs 4-7).
fn hybrid(sys: &Path, list: &str) {
    for (n, core) in [(0, 0), (1, 0), (2, 4), (3, 4), (8, 8), (9, 8)] {
        cpu(sys, n, 0, core);
    }
    for n in 4..8 {
        cpu(sys, n, 0, 12 + n);
    }
    fs::create_dir_all(sys.join("devices/cpu_core")).unwrap();
    fs::write(sys.join("devices/cpu_core/cpus"), list).unwrap();
}

#[test]
fn cores_are_counted_once_per_pair_of_threads() {
    let sys = tempfile::tempdir().unwrap();
    four_cores(sys.path());
    // Other entries of the folder are not CPUs.
    fs::create_dir_all(sys.path().join("devices/system/cpu/cpufreq")).unwrap();
    fs::write(sys.path().join("devices/system/cpu/online"), "0-7\n").unwrap();
    assert_eq!(performance_cores_at(sys.path(), &any()), Some(4));
    // The same core number in a second package is another core.
    for n in 8..12 {
        cpu(sys.path(), n, 1, n % 4);
    }
    assert_eq!(performance_cores_at(sys.path(), &any()), Some(8));
}

#[test]
fn a_hybrid_cpu_counts_its_fast_cores() {
    let sys = tempfile::tempdir().unwrap();
    hybrid(sys.path(), "0-3,8\n");
    assert_eq!(performance_cores_at(sys.path(), &any()), Some(3));
}

#[test]
fn an_empty_fast_list_counts_every_core() {
    let sys = tempfile::tempdir().unwrap();
    hybrid(sys.path(), "\n");
    assert_eq!(performance_cores_at(sys.path(), &any()), Some(7));
}

#[test]
fn only_the_cpus_the_process_may_use_count() {
    let sys = tempfile::tempdir().unwrap();
    four_cores(sys.path());
    // Two threads of one core, and two cores.
    assert_eq!(performance_cores_at(sys.path(), &only(&[0, 4])), Some(1));
    assert_eq!(performance_cores_at(sys.path(), &only(&[0, 1])), Some(2));
    let sys = tempfile::tempdir().unwrap();
    hybrid(sys.path(), "0-3,8\n");
    assert_eq!(
        performance_cores_at(sys.path(), &only(&[0, 1, 2, 5])),
        Some(2)
    );
    // Only efficient cores allowed: those are the ones there are.
    assert_eq!(performance_cores_at(sys.path(), &only(&[4, 5])), Some(2));
}

#[test]
fn an_empty_sys_has_no_count() {
    let sys = tempfile::tempdir().unwrap();
    assert_eq!(
        performance_cores_at(&sys.path().join("missing"), &any()),
        None
    );
    assert_eq!(performance_cores_at(sys.path(), &any()), None);
    fs::create_dir_all(sys.path().join("devices/system/cpu/cpu0")).unwrap();
    assert_eq!(performance_cores_at(sys.path(), &any()), None);
}

#[test]
fn workers_fit_the_cpus_they_may_use() {
    // Performance cores, else the CPUs the process may use, minus the
    // callback's own, at most 7.
    assert_eq!(workers_for(Some(12), 24), 7);
    assert_eq!(workers_for(Some(4), 24), 3);
    assert_eq!(workers_for(Some(12), 2), 1);
    assert_eq!(workers_for(Some(12), 1), 0);
    assert_eq!(workers_for(None, 8), 7);
    assert_eq!(workers_for(None, 3), 2);
    assert_eq!(workers_for(None, 1), 0);
    assert_eq!(workers_for(Some(1), 0), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn this_machine_has_a_core_count() {
    let parallelism = std::thread::available_parallelism().map_or(1, |n| n.get());
    let cores = performance_cores_at(Path::new("/sys"), &any());
    let workers = default_workers();
    println!("{cores:?} performance cores, {parallelism} CPUs allowed, {workers} workers");
    assert!(cores.is_some_and(|c| c >= 1));
    // Never more workers than the CPUs this process may use, less one
    // (`taskset -c 0,1` gives at most 1).
    assert!(workers <= parallelism.saturating_sub(1).min(7), "{workers}");
}

#[cfg(target_os = "linux")]
mod live {
    use core_engine::backend::StereoBuf;
    use core_engine::graph::exec::{Graph, InsertInit, Runner};
    use core_engine::graph::{
        EffectNode, GraphSpec, InputSpec, InsertSpec, NodeSpec, ProcessStatus, StripSpec, Tap,
        TestMode, TestNode, plan,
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

    /// RLIMIT_RTTIME for this process, as rtkit's path sets it.
    fn set_rttime(soft: u64, hard: u64) {
        let l = libc::rlimit {
            rlim_cur: soft,
            rlim_max: hard,
        };
        // SAFETY: `l` is a valid rlimit; lowering needs no privilege.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, &l) }, 0);
    }

    /// Each render worker's name, policy and context switches.
    fn worker_stats() -> Vec<String> {
        let mut out = Vec::new();
        for t in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
            let comm = std::fs::read_to_string(t.path().join("comm")).unwrap_or_default();
            if !comm.starts_with("vizdaw-render") {
                continue;
            }
            let status = std::fs::read_to_string(t.path().join("status")).unwrap_or_default();
            let field = |k: &str| {
                status
                    .lines()
                    .find(|l| l.starts_with(k))
                    .map(|l| l[k.len()..].trim().to_owned())
                    .unwrap_or_default()
            };
            let stat = std::fs::read_to_string(t.path().join("stat")).unwrap_or_default();
            let after = stat.rsplit(')').next().unwrap_or("");
            let fields: Vec<&str> = after.split_whitespace().collect();
            // Fields after the name start at 3 (state); policy is 41, rt_priority 40.
            let policy = fields.get(41 - 3).copied().unwrap_or("?");
            let prio = fields.get(40 - 3).copied().unwrap_or("?");
            out.push(format!(
                "{} policy {policy} prio {prio} voluntary {} involuntary {}",
                comm.trim(),
                field("voluntary_ctxt_switches:"),
                field("nonvoluntary_ctxt_switches:")
            ));
        }
        out
    }

    /// An insert that keeps its thread busy for `.0` per block: a heavy
    /// plug-in.
    struct Burn(Duration);

    impl EffectNode for Burn {
        fn latency(&self) -> u32 {
            0
        }

        fn process(&mut self, _: u32, _: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
            let start = Instant::now();
            while start.elapsed() < self.0 {
                std::hint::spin_loop();
            }
            ProcessStatus::Ok
        }

        fn reset(&mut self) {}
    }

    /// `strips` strips of one insert each into a master: noise, or a
    /// `burn` per block when it is not zero.
    fn heavy_graph(strips: usize, burn: Duration, frames: u32) -> Graph {
        let mut spec = GraphSpec {
            nodes: Vec::new(),
            master: strips,
        };
        for _ in 0..strips {
            let mut s = StripSpec::new(None);
            s.inserts.push(InsertSpec {
                instance: None,
                latency: 0,
                bypass: false,
                sidechain: None,
            });
            spec.nodes.push(NodeSpec::Strip(s));
        }
        let mut m = StripSpec::new(None);
        m.inputs = (0..strips)
            .map(|from| InputSpec {
                from,
                tap: Tap::Post,
                gain: 0.1,
            })
            .collect();
        spec.nodes.push(NodeSpec::Strip(m));
        let p = plan(&spec, 96_000).unwrap();
        Graph::build(&spec, &p, frames, |idx, _| {
            if burn.is_zero() {
                InsertInit::Fresh(Box::new(TestNode::new(
                    TestMode::Noise {
                        seed: idx as u32 + 1,
                        level: 0.25,
                    },
                    0,
                )))
            } else {
                InsertInit::Fresh(Box::new(Burn(burn)))
            }
        })
    }

    /// Run by the overrun tests in a child process (VIZDAW_RT_CHILD), so a
    /// kill ends only the child.
    #[test]
    fn overrun_child() {
        let Ok(scenario) = std::env::var("VIZDAW_RT_CHILD") else {
            println!("skipped: a child of the overrun tests");
            return;
        };
        let num = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
        if let (Some(soft), Some(hard)) = (num("VIZDAW_RT_SOFT"), num("VIZDAW_RT_HARD")) {
            set_rttime(soft, hard);
        }
        let secs = num("VIZDAW_RT_SECS").unwrap_or(3);
        let burn = Duration::from_micros(num("VIZDAW_RT_BURN_US").unwrap_or(0));
        match scenario.as_str() {
            "spin" => {
                std::thread::spawn(move || {
                    promote_current_thread(10_000_000).unwrap();
                    println!("child: spinning real time for {secs} s");
                    let start = Instant::now();
                    while start.elapsed() < Duration::from_secs(secs) {
                        std::hint::spin_loop();
                    }
                    back_to_other();
                })
                .join()
                .unwrap();
            }
            "overload" => {
                let frames = 4096;
                let mut r =
                    Runner::parallel(heavy_graph(64, burn, frames), 7, Arc::new(LinuxRtPlatform))
                        .unwrap();
                r.set_env(RtEnv {
                    period_ns: 85_333_333,
                    workgroup: None,
                });
                let start = Instant::now();
                let mut blocks = 0u64;
                let mut longest = Duration::ZERO;
                while start.elapsed() < Duration::from_secs(secs) {
                    let t = Instant::now();
                    r.render(frames as usize, &[frames]);
                    longest = longest.max(t.elapsed());
                    blocks += 1;
                }
                println!(
                    "child: {blocks} blocks of {frames} back to back in {:?} (longest {longest:?}), faults {:?}",
                    start.elapsed(),
                    r.shared().take_faults()
                );
                for w in worker_stats() {
                    println!("child: {w}");
                }
            }
            other => panic!("no scenario {other}"),
        }
        println!("child: survived");
    }

    /// Runs `overrun_child` in a child process; its exit and output.
    fn child(scenario: &str, rttime: Option<(u64, u64)>, secs: u64) -> (String, String) {
        child_with(scenario, rttime, secs, 0)
    }

    fn child_with(
        scenario: &str,
        rttime: Option<(u64, u64)>,
        secs: u64,
        burn_us: u64,
    ) -> (String, String) {
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        c.env("VIZDAW_RT_BURN_US", burn_us.to_string());
        c.args([
            "--exact",
            "live::overrun_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("VIZDAW_RT_CHILD", scenario)
        .env("VIZDAW_RT_SECS", secs.to_string())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        if let Some((soft, hard)) = rttime {
            c.env("VIZDAW_RT_SOFT", soft.to_string())
                .env("VIZDAW_RT_HARD", hard.to_string());
        }
        let child = c.spawn().unwrap();
        let out = child.wait_with_output().unwrap();
        use std::os::unix::process::ExitStatusExt;
        let how = match (out.status.code(), out.status.signal()) {
            (Some(code), _) => format!("exit {code}"),
            (None, Some(sig)) => format!("signal {sig}"),
            _ => "?".to_owned(),
        };
        let text = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.find("child:").map(|i| &l[i..]))
            .collect::<Vec<_>>()
            .join("\n");
        (how, text)
    }

    /// The limit rtkit's path sets (F18): a real-time thread that runs
    /// 200 ms without sleeping is killed. This is the accepted risk.
    #[test]
    fn a_thread_that_never_sleeps_is_killed_at_the_limit() {
        let Some(_one) = live() else { return };
        let (how, text) = child("spin", Some((200_000, 200_000)), 1);
        println!("{how}\n{text}");
        assert_eq!(how, "signal 9", "SIGKILL");
    }

    /// Under the same limit, seven real-time workers given blocks back to
    /// back sleep between blocks, so the process lives on: light blocks,
    /// and blocks that take 120 % of their time (the numbers are printed).
    #[test]
    fn a_sustained_overload_outlives_the_limit() {
        let Some(_one) = live() else { return };
        // 64 inserts of 12.8 ms on 8 threads: about 102 ms of work per
        // 4096 frames, 120 % of 85.3 ms at 48 kHz.
        for burn_us in [0, 12_800] {
            let (how, text) = child_with("overload", Some((200_000, 200_000)), 3, burn_us);
            println!("inserts of {burn_us} µs: {how}\n{text}");
            assert_eq!(how, "exit 0");
            assert!(text.contains("child: survived"), "{text}");
            assert!(
                text.contains("policy 1 prio 60"),
                "the workers were FIFO: {text}"
            );
        }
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
