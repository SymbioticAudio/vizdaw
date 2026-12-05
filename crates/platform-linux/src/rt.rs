//! Real-time render workers on Linux (spec §7), as `platform-macos`'s
//! `rt.rs` is on the Mac: the waker, promotion and the core count.
//!
//! A worker becomes `SCHED_FIFO | SCHED_RESET_ON_FORK` at [`PRIORITY`],
//! kept one below the cap (`RLIMIT_RTPRIO`, or rtkit's
//! `MaxRealtimePriority`) so PipeWire's own thread, which takes the cap,
//! stays above it. The thread first asks the kernel itself
//! (`pthread_setschedparam`); refused (`EPERM`), it asks rtkit on the system
//! bus, after lowering `RLIMIT_RTTIME` to rtkit's `RTTimeUSecMax`.
//!
//! rtkit is asked once for the whole process ([`RTKIT_WAIT`] at most): its
//! refusal or absence is kept, so only the first engine's workers wait and
//! later ones are refused at once (no answer in time is asked again). The pool promotes a worker outside a
//! job, so that wait delays only the worker's first job, never a cycle. A
//! refusal raises `THREAD_POLICY_FAILED` in the pool; playback goes on.
//!
//! Accepted (F18): after rtkit, `RLIMIT_RTTIME`'s soft and hard limits are
//! both `RTTimeUSecMax` (200 ms by default), so a real-time thread that
//! runs that long without sleeping gets `SIGKILL` and VizDAW ends; a
//! recording is recovered at the next start. Measured on the box
//! (`rt_live`): a sustained overload does not do it, as every worker
//! sleeps between blocks; a worker held 200 ms within one block (a plug-in
//! that hangs) does. The lower limit stays for the process even when rtkit
//! then refuses (it counts real-time threads only).
//!
//! Workers: one per performance core the process may use (its affinity and
//! cgroup), less the callback's own, at most 7 ([`default_workers`]).
//!
//! The scheduling calls and rtkit exist on Linux only; elsewhere the crate
//! still builds and promotion answers "no rtkit here".

use core_engine::pool::{RtPlatform, RtWaker, StdPlatform};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// The workers' real-time priority when nothing caps it: below PipeWire's
/// data thread (`rt.prio`, 83 or 88).
pub const PRIORITY: i32 = 60;

/// How long the first promotion waits for rtkit.
pub const RTKIT_WAIT: Duration = Duration::from_secs(2);

/// The Linux platform for render workers. Its waker is `StdPlatform`'s
/// (`park` and `unpark`, a futex).
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxRtPlatform;

impl RtPlatform for LinuxRtPlatform {
    fn waker(&self) -> Box<dyn RtWaker> {
        StdPlatform.waker()
    }

    fn promote(&self, period_ns: u64) -> Result<(), String> {
        promote_current_thread(period_ns)
    }
}

/// Makes the calling thread real time: by the process's limits, else by
/// rtkit. A thread that already is real time is left as it is (the pool
/// promotes again at each new environment, and rtkit limits its calls).
/// `SCHED_FIFO` has no period, so `period_ns` is not used.
pub fn promote_current_thread(period_ns: u64) -> Result<(), String> {
    let _ = period_ns;
    if sys::is_real_time() {
        return Ok(());
    }
    match sys::by_limits(limits_priority(sys::rtprio_limit())) {
        Ok(()) => Ok(()),
        Err(libc::EPERM) => {
            let (pid, tid) = (sys::pid(), sys::tid());
            RTKIT.ask(
                || within(RTKIT_WAIT, move || sys::first_ask(pid, tid)),
                sys::ask_again,
            )
        }
        Err(e) => Err(format!("pthread_setschedparam failed ({e})")),
    }
}

/// [`PRIORITY`], kept one below `cap` and at least 1; None when `cap`
/// allows no real-time priority.
fn priority_under(cap: u64) -> Option<i32> {
    let below = cap.checked_sub(1)?;
    Some(
        i32::try_from(below.min(PRIORITY as u64))
            .unwrap_or(PRIORITY)
            .max(1),
    )
}

/// The priority to ask the kernel for under `RLIMIT_RTPRIO` = `cap`. With
/// a cap of 0 only a privileged thread passes, at [`PRIORITY`].
fn limits_priority(cap: u64) -> i32 {
    priority_under(cap).unwrap_or(PRIORITY)
}

/// Why the first ask failed.
#[derive(Debug, PartialEq)]
enum Fail {
    /// rtkit refused, or there is none: kept for the process.
    Refused(String),
    /// No answer in time: the next caller asks again.
    Late(String),
}

/// rtkit's one answer for the process.
enum Answer<B> {
    Unasked,
    Works(B),
    Refused(String),
}

/// Asks rtkit once for the process (F18).
struct Memo<B> {
    answer: Mutex<Answer<B>>,
}

impl<B> Memo<B> {
    const fn new() -> Memo<B> {
        Memo {
            answer: Mutex::new(Answer::Unasked),
        }
    }

    /// The first caller runs `first` while later callers wait for its
    /// answer. A refusal or absence is kept and given at once from then
    /// on; no answer in time is not, so the next caller asks again. Once
    /// rtkit works each caller runs `again` (its own thread); a failure
    /// there is not kept, as rtkit also refuses a burst of calls.
    fn ask(
        &self,
        first: impl FnOnce() -> Result<B, Fail>,
        again: impl FnOnce(&B) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut answer = self.answer.lock().unwrap_or_else(PoisonError::into_inner);
        match &*answer {
            Answer::Refused(why) => return Err(why.clone()),
            Answer::Works(rtkit) => return again(rtkit),
            Answer::Unasked => {}
        }
        match first() {
            Ok(rtkit) => {
                *answer = Answer::Works(rtkit);
                Ok(())
            }
            Err(Fail::Refused(why)) => {
                *answer = Answer::Refused(why.clone());
                Err(why)
            }
            Err(Fail::Late(why)) => Err(why),
        }
    }
}

static RTKIT: Memo<sys::Rtkit> = Memo::new();

/// `f` on a helper thread, at most `limit`: its error is a refusal; past
/// the limit, or with no thread, it is late (the helper ends when its own
/// calls time out).
fn within<T: Send + 'static>(
    limit: Duration,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, Fail> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("vizdaw-rtkit".to_owned())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .map_err(|e| Fail::Late(format!("no thread to ask rtkit: {e}")))?;
    match rx.recv_timeout(limit) {
        Ok(answer) => answer.map_err(Fail::Refused),
        Err(_) => Err(Fail::Late(format!("rtkit did not answer in {limit:?}"))),
    }
}

/// Performance cores under `sys` (`/sys`) among the CPUs in `allowed`
/// (all when empty): the distinct `(physical_package_id, core_id)` of
/// `devices/system/cpu/cpu*/topology`. When `devices/cpu_core/cpus` lists
/// some of those CPUs (a hybrid CPU's fast cores), only those. None when
/// no topology could be read.
pub fn performance_cores_at(sys: &Path, allowed: &BTreeSet<u32>) -> Option<usize> {
    let cpus = std::fs::read_dir(sys.join("devices/system/cpu")).ok()?;
    let mut topology = Vec::new();
    for entry in cpus.flatten() {
        let name = entry.file_name();
        let Some(n) = name
            .to_str()
            .and_then(|s| s.strip_prefix("cpu"))
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if !allowed.is_empty() && !allowed.contains(&n) {
            continue;
        }
        let dir = entry.path().join("topology");
        let number = |file: &str| -> Option<i64> {
            std::fs::read_to_string(dir.join(file))
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        if let (Some(package), Some(core)) = (number("physical_package_id"), number("core_id")) {
            topology.push((n, (package, core)));
        }
    }
    if topology.is_empty() {
        return None;
    }
    let fast = std::fs::read_to_string(sys.join("devices/cpu_core/cpus"))
        .map(|list| cpu_list(&list))
        .unwrap_or_default();
    let all: BTreeSet<_> = topology.iter().map(|(_, core)| *core).collect();
    let fast: BTreeSet<_> = topology
        .iter()
        .filter(|(n, _)| fast.contains(n))
        .map(|(_, core)| *core)
        .collect();
    Some(if fast.is_empty() { all } else { fast }.len())
}

/// The CPUs of a kernel CPU list ("0-3,8"); unreadable parts are skipped.
fn cpu_list(list: &str) -> BTreeSet<u32> {
    let mut cpus = BTreeSet::new();
    for part in list.trim().split(',') {
        let part = part.trim();
        let range: Option<(u32, u32)> = match part.split_once('-') {
            Some((a, b)) => a.trim().parse().ok().zip(b.trim().parse().ok()),
            None => part.parse().ok().map(|n| (n, n)),
        };
        if let Some((a, b)) = range {
            cpus.extend(a..=b);
        }
    }
    cpus
}

/// The spec's worker count, `min(performance cores − 1, 7)`, for `cores`
/// performance cores (None: unknown) on `parallelism` CPUs the process may
/// use (`available_parallelism`: its affinity and cgroup): never more
/// cores than those CPUs, and those CPUs when the cores are unknown.
pub fn workers_for(cores: Option<usize>, parallelism: usize) -> usize {
    cores
        .map_or(parallelism, |c| c.min(parallelism))
        .saturating_sub(1)
        .min(7)
}

/// [`workers_for`] this machine and process.
pub fn default_workers() -> usize {
    let parallelism = std::thread::available_parallelism().map_or(1, |n| n.get());
    workers_for(
        performance_cores_at(Path::new("/sys"), &sys::allowed_cpus()),
        parallelism,
    )
}

#[cfg(target_os = "linux")]
mod sys {
    //! The scheduling calls and rtkit.

    use super::priority_under;
    use std::collections::BTreeSet;
    use std::time::Duration;
    use zbus::blocking::{Connection, connection};
    use zbus::zvariant::OwnedValue;

    const RTKIT: &str = "org.freedesktop.RealtimeKit1";
    const RTKIT_PATH: &str = "/org/freedesktop/RealtimeKit1";
    const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

    /// Each call to rtkit, and opening the bus, at most this long.
    const CALL_WAIT: Duration = super::RTKIT_WAIT;

    /// The system bus and the priority rtkit allows us.
    pub(super) struct Rtkit {
        bus: Connection,
        priority: u32,
    }

    /// The CPUs this process may run on (`sched_getaffinity`); empty when
    /// unknown.
    pub(super) fn allowed_cpus() -> BTreeSet<u32> {
        // SAFETY: a zeroed cpu_set_t is a valid empty set.
        let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::cpu_set_t>();
        // SAFETY: `set` is a writable cpu_set_t of `size` bytes; 0 is this
        // thread, whose affinity the process's threads inherit.
        if unsafe { libc::sched_getaffinity(0, size, &mut set) } != 0 {
            return BTreeSet::new();
        }
        let max = u32::try_from(libc::CPU_SETSIZE).unwrap_or(0);
        // SAFETY: `set` is initialised and `n` is below CPU_SETSIZE.
        (0..max)
            .filter(|&n| unsafe { libc::CPU_ISSET(n as usize, &set) })
            .collect()
    }

    /// Whether the calling thread is `SCHED_FIFO` or `SCHED_RR`.
    pub(super) fn is_real_time() -> bool {
        // SAFETY: 0 names the calling thread; the call only reads.
        let policy = unsafe { libc::sched_getscheduler(0) } & !libc::SCHED_RESET_ON_FORK;
        policy == libc::SCHED_FIFO || policy == libc::SCHED_RR
    }

    /// `RLIMIT_RTPRIO` (soft), `u64::MAX` for none.
    pub(super) fn rtprio_limit() -> u64 {
        limit(libc::RLIMIT_RTPRIO).map_or(0, |l| l.rlim_cur)
    }

    fn limit(resource: libc::__rlimit_resource_t) -> Option<libc::rlimit> {
        let mut l = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `l` is a valid rlimit to write.
        (unsafe { libc::getrlimit(resource, &mut l) } == 0).then_some(l)
    }

    /// `SCHED_FIFO | SCHED_RESET_ON_FORK` at `priority` for the calling
    /// thread, by the process's own rights; else the error number
    /// (`EPERM`: not allowed).
    pub(super) fn by_limits(priority: i32) -> Result<(), i32> {
        let param = libc::sched_param {
            sched_priority: priority,
        };
        let policy = libc::SCHED_FIFO | libc::SCHED_RESET_ON_FORK;
        // SAFETY: `pthread_self` is the calling thread, alive for the call;
        // `param` is a valid sched_param.
        let rc = unsafe { libc::pthread_setschedparam(libc::pthread_self(), policy, &param) };
        if rc == 0 { Ok(()) } else { Err(rc) }
    }

    /// The first ask: rtkit's limits, `RLIMIT_RTTIME` lowered to them, and
    /// thread `tid` of process `pid` made real time (any thread may ask).
    pub(super) fn first_ask(pid: u64, tid: u64) -> Result<Rtkit, String> {
        let bus = connection::Builder::system()
            .and_then(|b| b.method_timeout(CALL_WAIT).build())
            .map_err(|e| format!("no system bus: {}", why(&e)))?;
        let max: i32 = property(&bus, "MaxRealtimePriority")?;
        let rttime: i64 = property(&bus, "RTTimeUSecMax")?;
        let priority = u64::try_from(max)
            .ok()
            .and_then(priority_under)
            .and_then(|p| u32::try_from(p).ok())
            .ok_or_else(|| format!("rtkit allows no real-time priority ({max})"))?;
        let rttime =
            u64::try_from(rttime).map_err(|_| format!("rtkit's RTTimeUSecMax {rttime}"))?;
        lower_rttime(rttime)?;
        let rtkit = Rtkit { bus, priority };
        make_real_time(&rtkit, pid, tid)?;
        Ok(rtkit)
    }

    /// The calling thread made real time by rtkit that worked before.
    pub(super) fn ask_again(rtkit: &Rtkit) -> Result<(), String> {
        make_real_time(rtkit, pid(), tid())
    }

    pub(super) fn pid() -> u64 {
        u64::from(std::process::id())
    }

    pub(super) fn tid() -> u64 {
        // SAFETY: `gettid` has no preconditions and cannot fail.
        let tid = unsafe { libc::gettid() };
        u64::try_from(tid).unwrap_or(0)
    }

    fn make_real_time(rtkit: &Rtkit, pid: u64, tid: u64) -> Result<(), String> {
        rtkit
            .bus
            .call_method(
                Some(RTKIT),
                RTKIT_PATH,
                Some(RTKIT),
                "MakeThreadRealtimeWithPID",
                &(pid, tid, rtkit.priority),
            )
            .map(|_| ())
            .map_err(|e| format!("rtkit refused: {}", why(&e)))
    }

    fn property<T: TryFrom<OwnedValue>>(bus: &Connection, name: &str) -> Result<T, String> {
        let reply = bus
            .call_method(
                Some(RTKIT),
                RTKIT_PATH,
                Some(PROPERTIES),
                "Get",
                &(RTKIT, name),
            )
            .map_err(|e| format!("no rtkit: {}", why(&e)))?;
        let value: OwnedValue = reply
            .body()
            .deserialize()
            .map_err(|e| format!("rtkit's {name}: {}", why(&e)))?;
        T::try_from(value).map_err(|_| format!("rtkit's {name} has another type"))
    }

    /// Lowers `RLIMIT_RTTIME` (soft and hard) to `max_us` where it is
    /// higher: rtkit refuses a process without that limit.
    fn lower_rttime(max_us: u64) -> Result<(), String> {
        let Some(old) = limit(libc::RLIMIT_RTTIME) else {
            return Err("getrlimit(RLIMIT_RTTIME) failed".to_owned());
        };
        if old.rlim_cur <= max_us && old.rlim_max <= max_us {
            return Ok(());
        }
        let new = libc::rlimit {
            rlim_cur: old.rlim_cur.min(max_us),
            rlim_max: old.rlim_max.min(max_us),
        };
        // SAFETY: `new` is a valid rlimit; lowering needs no privilege.
        if unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, &new) } == 0 {
            Ok(())
        } else {
            Err(format!(
                "setrlimit(RLIMIT_RTTIME) failed ({})",
                std::io::Error::last_os_error()
            ))
        }
    }

    /// The D-Bus error's name and text, else the failure's text.
    fn why(e: &zbus::Error) -> String {
        match e {
            zbus::Error::MethodError(name, text, _) => match text {
                Some(t) => format!("{name}: {t}"),
                None => name.to_string(),
            },
            other => other.to_string(),
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod sys {
    //! No real-time calls or rtkit here: the crate builds, nothing more.

    /// Never made: there is no rtkit here.
    pub(super) enum Rtkit {}

    /// Unknown here: no filter.
    pub(super) fn allowed_cpus() -> std::collections::BTreeSet<u32> {
        std::collections::BTreeSet::new()
    }

    pub(super) fn is_real_time() -> bool {
        false
    }

    pub(super) fn rtprio_limit() -> u64 {
        0
    }

    /// Not allowed, as for a thread without the right: rtkit is next.
    pub(super) fn by_limits(_priority: i32) -> Result<(), i32> {
        Err(libc::EPERM)
    }

    pub(super) fn first_ask(_pid: u64, _tid: u64) -> Result<Rtkit, String> {
        Err("no rtkit here".to_owned())
    }

    pub(super) fn ask_again(rtkit: &Rtkit) -> Result<(), String> {
        match *rtkit {}
    }

    pub(super) fn pid() -> u64 {
        u64::from(std::process::id())
    }

    pub(super) fn tid() -> u64 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Instant;

    #[test]
    fn the_priority_stays_below_the_cap() {
        assert_eq!(priority_under(0), None);
        assert_eq!(priority_under(1), Some(1));
        assert_eq!(priority_under(2), Some(1));
        assert_eq!(priority_under(20), Some(19));
        assert_eq!(priority_under(61), Some(60));
        assert_eq!(priority_under(95), Some(60));
        assert_eq!(priority_under(u64::MAX), Some(60));
        assert_eq!(limits_priority(0), PRIORITY);
        assert_eq!(limits_priority(95), 60);
        assert_eq!(limits_priority(40), 39);
    }

    #[test]
    fn a_refusal_is_kept_for_the_process() {
        let memo: Memo<u32> = Memo::new();
        let asked = Cell::new(0);
        let first = || {
            asked.set(asked.get() + 1);
            Err::<u32, _>(Fail::Refused("rtkit refused: denied".to_owned()))
        };
        assert_eq!(
            memo.ask(first, |_| Ok(())),
            Err("rtkit refused: denied".to_owned())
        );
        // Another thread is refused at once, without asking.
        let again = std::thread::scope(|s| {
            s.spawn(|| memo.ask(|| panic!("asked a second time"), |_| panic!("asked again")))
                .join()
                .unwrap()
        });
        assert_eq!(again, Err("rtkit refused: denied".to_owned()));
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn once_rtkit_works_each_thread_asks_for_itself() {
        let memo: Memo<u32> = Memo::new();
        assert_eq!(memo.ask(|| Ok(19), |_| panic!("not yet")), Ok(()));
        let seen = Cell::new(0);
        let again = |p: &u32| {
            seen.set(*p);
            Ok(())
        };
        assert_eq!(memo.ask(|| panic!("asked first again"), again), Ok(()));
        assert_eq!(seen.get(), 19);
        // A later refusal (rtkit limits bursts) is not kept.
        let refused = memo.ask(|| panic!("first"), |_| Err("busy".to_owned()));
        assert_eq!(refused, Err("busy".to_owned()));
        assert_eq!(memo.ask(|| panic!("first"), |_| Ok(())), Ok(()));
    }

    #[test]
    fn the_first_ask_waits_at_most_its_limit() {
        let start = Instant::now();
        let r = within(Duration::from_millis(100), || {
            std::thread::sleep(Duration::from_millis(1000));
            Ok(7)
        });
        let waited = start.elapsed();
        assert_eq!(
            r,
            Err(Fail::Late("rtkit did not answer in 100ms".to_owned()))
        );
        assert!(waited < Duration::from_millis(900), "{waited:?}");
        let r = within(Duration::from_secs(5), || {
            Err::<u32, _>("denied".to_owned())
        });
        assert_eq!(r, Err(Fail::Refused("denied".to_owned())));
    }

    #[test]
    fn a_late_first_answer_is_asked_again() {
        let memo: Memo<u32> = Memo::new();
        let late = || Err(Fail::Late("rtkit did not answer in 2s".to_owned()));
        assert_eq!(
            memo.ask(late, |_| panic!("not yet")),
            Err("rtkit did not answer in 2s".to_owned())
        );
        let asked = Cell::new(false);
        let first = || {
            asked.set(true);
            Ok(19)
        };
        assert_eq!(memo.ask(first, |_| panic!("not yet")), Ok(()));
        assert!(asked.get(), "the next caller asks rtkit again");
        assert_eq!(memo.ask(|| panic!("first"), |_| Ok(())), Ok(()));
    }

    #[test]
    fn cpu_lists_are_read() {
        let all = |s: &str| cpu_list(s).into_iter().collect::<Vec<_>>();
        assert_eq!(all("0-3,8\n"), [0, 1, 2, 3, 8]);
        assert_eq!(all("5"), [5]);
        assert_eq!(all(""), Vec::<u32>::new());
        assert_eq!(all("0-1,x,4-"), [0, 1]);
    }

    #[test]
    fn off_linux_there_is_no_rtkit_here() {
        if cfg!(target_os = "linux") {
            return;
        }
        let r = std::thread::spawn(|| LinuxRtPlatform.promote(10_666_667))
            .join()
            .unwrap();
        assert_eq!(r, Err("no rtkit here".to_owned()));
    }
}
