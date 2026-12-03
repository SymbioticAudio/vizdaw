//! The ways the CLAP crasher kind goes down: [`Crash::Write`] unless
//! `<bundle path>.crash` names another ([`set_crash`]), so a test picks one
//! on its own copy of the bundle.

use std::path::{Path, PathBuf};

/// How the crasher goes down when it is activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crash {
    /// A write through a null pointer (SIGSEGV).
    Write,
    /// `abort` (SIGABRT).
    Abort,
    /// Recursion until the stack is used up (SIGSEGV or SIGBUS).
    Overflow,
    /// [`Crash::Write`] on a thread of its own.
    Thread,
    /// [`Crash::Write`] with the process's stderr closed.
    Quiet,
    /// [`Crash::Write`] after installing a SIGSEGV handler, as crash
    /// reporters do: it puts the handler it replaced back and returns.
    Chained,
    /// No crash: it ends the process itself, `exit(211)`.
    Exit,
}

impl Crash {
    const ALL: [Crash; 7] = [
        Crash::Write,
        Crash::Abort,
        Crash::Overflow,
        Crash::Thread,
        Crash::Quiet,
        Crash::Chained,
        Crash::Exit,
    ];
}

fn file(bundle: &Path) -> PathBuf {
    let mut p = bundle.as_os_str().to_owned();
    p.push(".crash");
    PathBuf::from(p)
}

/// Makes the crasher of the bundle copy at `bundle` go down as `how` (test
/// helper; panics on I/O errors).
pub fn set_crash(bundle: &Path, how: Crash) {
    std::fs::write(file(bundle), format!("{how:?}")).unwrap();
}

fn null_write() {
    // SAFETY: this is undefined behaviour by design: a deliberate null
    // write that raises SIGSEGV, for the scanner's crash tests.
    unsafe { std::ptr::null_mut::<u8>().write_volatile(1) };
}

#[expect(unconditional_recursion, reason = "it is meant to use up the stack")]
fn recurse(n: u64) -> u64 {
    let page = std::hint::black_box([n; 512]);
    recurse(n.wrapping_add(1)).wrapping_add(std::hint::black_box(page)[0])
}

/// Goes down as `bundle` says.
pub(crate) fn run(bundle: Option<&Path>) {
    let name = bundle.and_then(|b| std::fs::read_to_string(file(b)).ok());
    let how = Crash::ALL
        .into_iter()
        .find(|c| Some(format!("{c:?}")) == name)
        .unwrap_or(Crash::Write);
    match how {
        Crash::Write => {}
        Crash::Abort => std::process::abort(),
        Crash::Overflow => {
            std::hint::black_box(recurse(0));
        }
        Crash::Thread => {
            let _ = std::thread::spawn(null_write).join();
        }
        Crash::Quiet => {
            #[cfg(unix)]
            // SAFETY: a plain call; nothing here uses stderr afterwards.
            unsafe {
                libc::close(2);
            }
        }
        Crash::Chained => {
            #[cfg(unix)]
            chained::install();
        }
        Crash::Exit => std::process::exit(211),
    }
    null_write();
}

#[cfg(unix)]
mod chained {
    use std::cell::UnsafeCell;
    use std::mem::MaybeUninit;

    struct Old(UnsafeCell<MaybeUninit<libc::sigaction>>);
    // SAFETY: written once by `install`, before its handler can run.
    unsafe impl Sync for Old {}
    static OLD: Old = Old(UnsafeCell::new(MaybeUninit::uninit()));

    extern "C" fn handler(_: libc::c_int) {
        // SAFETY: `OLD` was filled by `install`; `sigaction` is
        // async-signal-safe. Returning runs the faulting write again.
        unsafe {
            libc::sigaction(libc::SIGSEGV, OLD.0.get().cast(), std::ptr::null_mut());
        }
    }

    pub fn install() {
        // SAFETY: a zeroed `sigaction` with its handler set is valid, and
        // `OLD` is this module's own storage.
        unsafe {
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::sigaction(libc::SIGSEGV, &new, OLD.0.get().cast());
        }
    }
}
