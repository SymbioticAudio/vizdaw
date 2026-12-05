//! What the MIDI code needs of a sequencer client: the seam it is tested
//! through. [`AlsaSeq`] is the real client (alsa-lib's);
//! [`fake::FakeSeq`] stands in for it in the tests.
//!
//! Time on the sequencer is the client's queue's real time, in
//! nanoseconds: a queue the client started, which counts from its start.

use crate::seq::event::{Body, RawEvent, SeqEvent, is_note};
use crate::seq::ffi::{
    self, Lib, SND_SEQ_ADDRESS_SUBSCRIBERS, SND_SEQ_ADDRESS_UNKNOWN, SND_SEQ_EVENT_LENGTH_FIXED,
    SND_SEQ_EVENT_LENGTH_MASK, SND_SEQ_EVENT_LENGTH_VARIABLE, SND_SEQ_EVENT_START,
    SND_SEQ_EVENT_SYSEX, SND_SEQ_NONBLOCK, SND_SEQ_OPEN_DUPLEX, SND_SEQ_PORT_CAP_NO_EXPORT,
    SND_SEQ_PORT_CAP_READ, SND_SEQ_PORT_CAP_SUBS_READ, SND_SEQ_PORT_CAP_SUBS_WRITE,
    SND_SEQ_PORT_CAP_WRITE, SND_SEQ_PORT_TYPE_APPLICATION, SND_SEQ_PORT_TYPE_MIDI_GENERIC,
    SND_SEQ_QUERY_SUBS_READ, SND_SEQ_QUERY_SUBS_WRITE, SND_SEQ_TIME_MODE_ABS,
    SND_SEQ_TIME_STAMP_REAL, snd_seq_addr_t, snd_seq_ev_ctrl_t, snd_seq_ev_ext_t,
    snd_seq_ev_note_t, snd_seq_event_data_t, snd_seq_event_t, snd_seq_query_subs_type_t,
    snd_seq_queue_status_t, snd_seq_real_time_t, snd_seq_t, snd_seq_timestamp_t,
};
use core_engine::BackendError;
use libc::{c_char, c_int, c_uint, pollfd};
use std::ffi::{CStr, CString};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A port's address: client and port number.
pub type Addr = (i32, i32);

/// A port as the sequencer lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqPort {
    /// Its client's number.
    pub client: i32,
    /// Its number in the client.
    pub port: i32,
    /// Its client's name.
    pub client_name: String,
    /// Its own name.
    pub port_name: String,
    /// Others may read it and subscribe to it (`CAP_READ` and
    /// `CAP_SUBS_READ`): a source.
    pub source: bool,
    /// Others may write it and subscribe to it (`CAP_WRITE` and
    /// `CAP_SUBS_WRITE`): a destination.
    pub destination: bool,
    /// Its owner keeps it to itself (`CAP_NO_EXPORT`).
    pub no_export: bool,
}

impl SeqPort {
    /// Its address.
    pub fn addr(&self) -> Addr {
        (self.client, self.port)
    }
}

/// The ports VizDAW makes on its clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    /// A source others may subscribe to ("VizDAW Out"): readable,
    /// subscribable, a MIDI application port.
    VirtualSource,
    /// What VizDAW sends to one destination through: readable, kept to
    /// itself (`NO_EXPORT`; its own subscription is allowed).
    Output,
    /// What VizDAW listens on: writable, kept to itself, its events
    /// stamped with the queue's real time.
    Input,
}

/// Why an event was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// The client's output pool is full (`-EAGAIN`, or `-EINTR`): try the
    /// same event again later.
    Again,
    /// Any other error (a negative errno): the event cannot go.
    Failed(i32),
}

impl SendError {
    /// The error of a negative errno that sending answered.
    pub fn from_errno(e: i32) -> SendError {
        match -e {
            libc::EAGAIN | libc::EINTR => SendError::Again,
            _ => SendError::Failed(e),
        }
    }
}

/// Why no event was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// Nothing waits (`-EAGAIN`), or the read was interrupted (`-EINTR`):
    /// wait for the next wake-up.
    Empty,
    /// The client's input pool overflowed (`-ENOSPC`, said once): events
    /// were lost. Reading goes on.
    Overflow,
    /// Any other error (a negative errno: `-ENODEV`, the sequencer went):
    /// the listener's thread ends.
    Failed(i32),
}

impl ReadError {
    /// The error of a negative errno that reading answered.
    pub fn from_errno(e: i32) -> ReadError {
        match -e {
            libc::EAGAIN | libc::EINTR => ReadError::Empty,
            libc::ENOSPC => ReadError::Overflow,
            _ => ReadError::Failed(e),
        }
    }
}

/// One sequencer client: its ports, subscriptions, sending and its queue.
pub trait SeqApi: Send {
    /// The client's number.
    fn client(&self) -> i32;
    /// Every port of every client, ours too.
    fn ports(&self) -> Vec<SeqPort>;
    /// Makes a port of ours; its number.
    fn make_port(&mut self, name: &str, kind: PortKind) -> Result<i32, BackendError>;
    /// Subscribes destination `to` to our port `own`. `Ok` too when it is
    /// subscribed already (`-EBUSY`).
    fn connect_to(&mut self, own: i32, to: Addr) -> Result<(), BackendError>;
    /// Subscribes our port `own` to source `from`. `Ok` too when it is
    /// subscribed already (`-EBUSY`).
    fn connect_from(&mut self, own: i32, from: Addr) -> Result<(), BackendError>;
    /// Ends that subscription; a source that went has none to end.
    fn disconnect_from(&mut self, own: i32, from: Addr);
    /// The sources our port `own` is subscribed to now
    /// (`snd_seq_query_port_subscribers`, `SND_SEQ_QUERY_SUBS_WRITE`). The
    /// kernel ends a subscription when its port goes, also when a port
    /// comes back under the same address.
    fn subscribed_from(&self, own: i32) -> Result<Vec<Addr>, BackendError>;
    /// The destinations subscribed to our port `own` now
    /// (`SND_SEQ_QUERY_SUBS_READ`).
    fn subscribed_to(&self, own: i32) -> Result<Vec<Addr>, BackendError>;
    /// Sends `e` from our port `own` to its subscribers through the
    /// client's queue, at the queue's real time `at_queue_ns` (absolute:
    /// `SND_SEQ_TIME_STAMP_REAL | SND_SEQ_TIME_MODE_ABS`). A time already
    /// past goes at the queue's next tick, after what is due before it;
    /// equal times keep the order they were sent in.
    fn send(&mut self, own: i32, at_queue_ns: u64, e: &SeqEvent) -> Result<(), SendError>;
    /// The client's queue's real time now (the adjusted reading of
    /// `snd_seq_get_queue_status`), ns.
    fn queue_ns(&mut self) -> u64;
    /// Removes every event of ours not yet played from the queue and the
    /// output pool (`snd_seq_drop_output`: `SND_SEQ_REMOVE_OUTPUT`).
    fn drop_output(&mut self);
}

/// Where a listener reads its client's events (`snd_seq_event_input` on a
/// client opened non-blocking).
pub trait SeqInput: Send {
    /// The next event that waits. A SysEx's bytes borrow the library's
    /// buffer until the next read.
    fn read(&mut self) -> Result<RawEvent<'_>, ReadError>;
}

/// The sequencer clients this process opened, so that VizDAW never lists
/// or listens to its own ports (a feedback loop).
static OWN_CLIENTS: Mutex<Vec<i32>> = Mutex::new(Vec::new());

fn own_clients_lock() -> MutexGuard<'static, Vec<i32>> {
    OWN_CLIENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The numbers of the clients this process has open.
pub fn own_clients() -> Vec<i32> {
    own_clients_lock().clone()
}

/// A client of this process in [`own_clients`] while it lives: made when
/// the client opens, dropped when it closes.
#[derive(Debug)]
pub struct OwnClient(i32);

impl OwnClient {
    /// Adds client `client`.
    pub fn register(client: i32) -> OwnClient {
        own_clients_lock().push(client);
        OwnClient(client)
    }
}

impl Drop for OwnClient {
    fn drop(&mut self) {
        let mut own = own_clients_lock();
        if let Some(i) = own.iter().position(|c| *c == self.0) {
            own.remove(i);
        }
    }
}

/// The sequencer device VizDAW opens: the system's.
pub const DEVICE: &str = "default";

/// Events in each of a client's two pools: the kernel's most. The input
/// pool's default of 200 overflows in a burst (preflight F6).
pub const POOL_EVENTS: usize = 2000;

/// alsa-lib's input buffer, in bytes: one event more than the input
/// pool holds, so that the longest event the kernel accepts can be read.
pub const INPUT_BUFFER_BYTES: usize = (POOL_EVENTS + 1) * size_of::<snd_seq_event_t>();

/// A failed call's error.
fn os(call: &'static str, status: c_int) -> BackendError {
    BackendError::Os { call, status }
}

/// `r`, or the error of a failed `call`.
fn check(call: &'static str, r: c_int) -> Result<c_int, BackendError> {
    if r < 0 { Err(os(call, r)) } else { Ok(r) }
}

/// A C string as text; null is empty.
fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: alsa-lib's texts end with a NUL and live as long as the
    // object they were read from, which outlives this copy.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// alsa-lib's text of a negative errno.
fn strerror(lib: &Lib, e: c_int) -> String {
    // SAFETY: `snd_strerror` returns a static text for any number.
    text(unsafe { (lib.snd_strerror)(e) })
}

/// A queue time as nanoseconds.
fn nanoseconds(t: snd_seq_real_time_t) -> u64 {
    u64::from(t.tv_sec) * 1_000_000_000 + u64::from(t.tv_nsec)
}

/// Nanoseconds as a queue time.
fn real_time(ns: u64) -> snd_seq_real_time_t {
    snd_seq_real_time_t {
        tv_sec: (ns / 1_000_000_000) as c_uint,
        tv_nsec: (ns % 1_000_000_000) as c_uint,
    }
}

/// An object alsa-lib allocated (`snd_*_malloc`), freed with it.
struct Info<T> {
    ptr: *mut T,
    free: unsafe extern "C" fn(*mut T),
}

impl<T> Info<T> {
    /// A new one; `call` names the allocation in the error.
    fn new(
        call: &'static str,
        malloc: unsafe extern "C" fn(*mut *mut T) -> c_int,
        free: unsafe extern "C" fn(*mut T),
    ) -> Result<Info<T>, BackendError> {
        let mut ptr = null_mut();
        // SAFETY: `ptr` is a valid out-pointer; `malloc` and `free` are a
        // pair of the library's.
        let r = unsafe { malloc(&mut ptr) };
        if r < 0 || ptr.is_null() {
            return Err(os(call, if r < 0 { r } else { -libc::ENOMEM }));
        }
        Ok(Info { ptr, free })
    }
}

impl<T> Drop for Info<T> {
    fn drop(&mut self) {
        // SAFETY: allocated by the matching `malloc`, freed once.
        unsafe { (self.free)(self.ptr) }
    }
}

/// An open sequencer handle, closed when dropped.
struct Handle {
    lib: &'static Lib,
    seq: *mut snd_seq_t,
}

impl Handle {
    /// Opens `device` duplex and non-blocking as client `name`. A failure
    /// is `Unavailable`, with alsa-lib's reason.
    fn open(
        lib: Result<&'static Lib, &'static str>,
        device: &str,
        name: &str,
    ) -> Result<Handle, BackendError> {
        let unavailable = |why: &str| {
            BackendError::Unavailable(format!("the ALSA sequencer is not available ({why})"))
        };
        let lib = lib.map_err(unavailable)?;
        let cdevice =
            CString::new(device).map_err(|_| unavailable(&strerror(lib, -libc::EINVAL)))?;
        let cname = CString::new(name).map_err(|_| os("snd_seq_set_client_name", -libc::EINVAL))?;
        let mut seq = null_mut();
        // SAFETY: `seq` is a valid out-pointer; the name is a C string.
        let r = unsafe {
            (lib.snd_seq_open)(
                &mut seq,
                cdevice.as_ptr(),
                SND_SEQ_OPEN_DUPLEX,
                SND_SEQ_NONBLOCK,
            )
        };
        if r < 0 || seq.is_null() {
            let e = if r < 0 { r } else { -libc::ENODEV };
            return Err(unavailable(&strerror(lib, e)));
        }
        let handle = Handle { lib, seq };
        // SAFETY: the handle is open.
        check("snd_seq_set_client_name", unsafe {
            (lib.snd_seq_set_client_name)(seq, cname.as_ptr())
        })?;
        Ok(handle)
    }

    /// Every port of every client.
    fn ports(&self) -> Vec<SeqPort> {
        let lib = self.lib;
        let mut out = Vec::new();
        let (Ok(client), Ok(port)) = (
            Info::new(
                "snd_seq_client_info_malloc",
                lib.snd_seq_client_info_malloc,
                lib.snd_seq_client_info_free,
            ),
            Info::new(
                "snd_seq_port_info_malloc",
                lib.snd_seq_port_info_malloc,
                lib.snd_seq_port_info_free,
            ),
        ) else {
            return out;
        };
        let both = |caps: c_uint, want: c_uint| caps & want == want;
        // SAFETY: the handle is open and both infos are allocated; the
        // texts are copied before the next query.
        unsafe {
            (lib.snd_seq_client_info_set_client)(client.ptr, -1);
            while (lib.snd_seq_query_next_client)(self.seq, client.ptr) >= 0 {
                let number = (lib.snd_seq_client_info_get_client)(client.ptr);
                let client_name = text((lib.snd_seq_client_info_get_name)(client.ptr));
                (lib.snd_seq_port_info_set_client)(port.ptr, number);
                (lib.snd_seq_port_info_set_port)(port.ptr, -1);
                while (lib.snd_seq_query_next_port)(self.seq, port.ptr) >= 0 {
                    let caps = (lib.snd_seq_port_info_get_capability)(port.ptr);
                    out.push(SeqPort {
                        client: number,
                        port: (lib.snd_seq_port_info_get_port)(port.ptr),
                        client_name: client_name.clone(),
                        port_name: text((lib.snd_seq_port_info_get_name)(port.ptr)),
                        source: both(caps, SND_SEQ_PORT_CAP_READ | SND_SEQ_PORT_CAP_SUBS_READ),
                        destination: both(
                            caps,
                            SND_SEQ_PORT_CAP_WRITE | SND_SEQ_PORT_CAP_SUBS_WRITE,
                        ),
                        no_export: both(caps, SND_SEQ_PORT_CAP_NO_EXPORT),
                    });
                }
            }
        }
        out
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed once. The kernel ends the
        // client's subscriptions and throws its queue away.
        unsafe { (self.lib.snd_seq_close)(self.seq) };
    }
}

/// Every port of every client now, read through a short client of its
/// own (`Err`: no sequencer).
pub fn ports_now() -> Result<Vec<SeqPort>, BackendError> {
    Ok(Handle::open(ffi::lib(), DEVICE, "VizDAW")?.ports())
}

/// A client of alsa-lib's sequencer, as VizDAW uses one: opened duplex
/// and non-blocking, a MIDI 1.0 client (the kernel converts what MIDI 2.0
/// devices send), both pools at [`POOL_EVENTS`], a queue of its own
/// started, and listed in [`own_clients`] while it is open.
pub struct AlsaSeq {
    // Field order: the client closes before it leaves `own_clients`.
    handle: Handle,
    status: Info<snd_seq_queue_status_t>,
    client: i32,
    queue: c_int,
    /// The last queue time read.
    queue_ns: u64,
    _own: OwnClient,
}

// SAFETY: an alsa-lib handle is not tied to the thread that opened it.
// `AlsaSeq` is used by one thread at a time: its owner's, or under the
// lock it is shared with.
unsafe impl Send for AlsaSeq {}

impl std::fmt::Debug for AlsaSeq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlsaSeq")
            .field("client", &self.client)
            .field("queue", &self.queue)
            .finish_non_exhaustive()
    }
}

impl AlsaSeq {
    /// Opens client `name` on the system's sequencer.
    pub fn open(name: &str) -> Result<AlsaSeq, BackendError> {
        AlsaSeq::open_on(DEVICE, name)
    }

    /// Opens client `name` on sequencer device `device`. Without the
    /// sequencer (or the library) it is `Unavailable`: "the ALSA sequencer
    /// is not available (…)", with alsa-lib's reason.
    pub fn open_on(device: &str, name: &str) -> Result<AlsaSeq, BackendError> {
        AlsaSeq::open_with(ffi::lib(), device, name)
    }

    /// The same through this library.
    fn open_with(
        lib: Result<&'static Lib, &'static str>,
        device: &str,
        name: &str,
    ) -> Result<AlsaSeq, BackendError> {
        let handle = Handle::open(lib, device, name)?;
        let (lib, seq) = (handle.lib, handle.seq);
        // SAFETY: the handle is open; the queue is ours.
        let (client, queue) = unsafe {
            check(
                "snd_seq_set_client_pool_output",
                (lib.snd_seq_set_client_pool_output)(seq, POOL_EVENTS),
            )?;
            check(
                "snd_seq_set_client_pool_input",
                (lib.snd_seq_set_client_pool_input)(seq, POOL_EVENTS),
            )?;
            // alsa-lib reads into a buffer of 500 events (14 000 bytes); a
            // variable event longer than that stays at the head of the
            // input pool, and every read answers `-EAGAIN`. Room for the
            // longest event the input pool can hold.
            check(
                "snd_seq_set_input_buffer_size",
                (lib.snd_seq_set_input_buffer_size)(seq, INPUT_BUFFER_BYTES),
            )?;
            let client = check("snd_seq_client_id", (lib.snd_seq_client_id)(seq))?;
            let queue = check(
                "snd_seq_alloc_named_queue",
                (lib.snd_seq_alloc_named_queue)(seq, c"VizDAW".as_ptr()),
            )?;
            // `snd_seq_start_queue`: a direct event, out at the drain.
            let start = c_int::from(SND_SEQ_EVENT_START);
            check(
                "snd_seq_control_queue",
                (lib.snd_seq_control_queue)(seq, queue, start, 0, null_mut()),
            )?;
            check("snd_seq_drain_output", (lib.snd_seq_drain_output)(seq))?;
            (client, queue)
        };
        let status = Info::new(
            "snd_seq_queue_status_malloc",
            lib.snd_seq_queue_status_malloc,
            lib.snd_seq_queue_status_free,
        )?;
        Ok(AlsaSeq {
            handle,
            status,
            client,
            queue,
            queue_ns: 0,
            _own: OwnClient::register(client),
        })
    }

    /// The descriptors to `poll` for its input.
    pub fn poll_fds(&self) -> Vec<pollfd> {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        let events = libc::POLLIN;
        let none = pollfd {
            fd: -1,
            events: 0,
            revents: 0,
        };
        // SAFETY: the handle is open; `fds` has room for its length.
        unsafe {
            let n = (lib.snd_seq_poll_descriptors_count)(seq, events);
            let mut fds = vec![none; usize::try_from(n).unwrap_or(0)];
            let space = fds.len() as c_uint;
            let got = (lib.snd_seq_poll_descriptors)(seq, fds.as_mut_ptr(), space, events);
            fds.truncate(usize::try_from(got).unwrap_or(0));
            fds
        }
    }

    /// Throws away every event that waits for us: in the kernel's input
    /// pool and in alsa-lib's buffer (`snd_seq_drop_input`).
    pub fn drop_input(&mut self) {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        // SAFETY: the handle is open.
        unsafe { (lib.snd_seq_drop_input)(seq) };
    }

    /// alsa-lib's text of a negative errno.
    pub fn error_text(&self, e: i32) -> String {
        strerror(self.handle.lib, e)
    }

    /// The subscribers of our port `own`, of one kind.
    fn subscribers(
        &self,
        own: i32,
        kind: snd_seq_query_subs_type_t,
    ) -> Result<Vec<Addr>, BackendError> {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        let query = Info::new(
            "snd_seq_query_subscribe_malloc",
            lib.snd_seq_query_subscribe_malloc,
            lib.snd_seq_query_subscribe_free,
        )?;
        let root = snd_seq_addr_t {
            client: self.client as u8,
            port: own as u8,
        };
        let mut out = Vec::new();
        // SAFETY: the handle is open, the query allocated; `root` is
        // copied by the setter; the address read belongs to the query.
        unsafe {
            (lib.snd_seq_query_subscribe_set_root)(query.ptr, &root);
            (lib.snd_seq_query_subscribe_set_type)(query.ptr, kind);
            // A port has far fewer subscribers than this.
            for index in 0..4096 {
                (lib.snd_seq_query_subscribe_set_index)(query.ptr, index);
                let r = (lib.snd_seq_query_port_subscribers)(seq, query.ptr);
                if r == -libc::ENOENT {
                    break;
                }
                check("snd_seq_query_port_subscribers", r)?;
                let a = (lib.snd_seq_query_subscribe_get_addr)(query.ptr);
                if let Some(a) = a.as_ref() {
                    out.push((i32::from(a.client), i32::from(a.port)));
                }
            }
        }
        Ok(out)
    }
}

/// `r` of a subscription: `Ok` too when it is there already (`-EBUSY`).
fn subscribed(call: &'static str, r: c_int) -> Result<(), BackendError> {
    if r >= 0 || r == -libc::EBUSY {
        Ok(())
    } else {
        Err(os(call, r))
    }
}

/// The event that sends `e` from port `own` of `client` to its
/// subscribers through `queue`, at the queue's real time `at_ns`
/// (`SND_SEQ_TIME_STAMP_REAL | SND_SEQ_TIME_MODE_ABS`). A SysEx's bytes
/// are borrowed from `e` (`data.ext`).
fn event(client: i32, queue: c_int, own: i32, at_ns: u64, e: &SeqEvent) -> snd_seq_event_t {
    // Every byte of the data is set: a note's last four stay zero.
    let zero = snd_seq_ev_ctrl_t {
        channel: 0,
        unused: [0; 3],
        param: 0,
        value: 0,
    };
    let mut ev = snd_seq_event_t {
        r#type: 0,
        flags: SND_SEQ_TIME_STAMP_REAL | SND_SEQ_TIME_MODE_ABS | SND_SEQ_EVENT_LENGTH_FIXED,
        tag: 0,
        queue: queue as u8,
        time: snd_seq_timestamp_t {
            time: real_time(at_ns),
        },
        source: snd_seq_addr_t {
            client: client as u8,
            port: own as u8,
        },
        dest: snd_seq_addr_t {
            client: SND_SEQ_ADDRESS_SUBSCRIBERS,
            port: SND_SEQ_ADDRESS_UNKNOWN,
        },
        data: snd_seq_event_data_t { control: zero },
    };
    match e {
        SeqEvent::Short {
            kind,
            channel,
            param,
            value,
        } => {
            ev.r#type = *kind;
            if is_note(*kind) {
                ev.data.note = snd_seq_ev_note_t {
                    channel: *channel,
                    note: *param as u8,
                    velocity: *value as u8,
                    off_velocity: 0,
                    duration: 0,
                };
            } else {
                ev.data.control = snd_seq_ev_ctrl_t {
                    channel: *channel,
                    unused: [0; 3],
                    param: *param,
                    value: *value,
                };
            }
        }
        SeqEvent::Sysex(bytes) => {
            ev.r#type = SND_SEQ_EVENT_SYSEX;
            ev.flags = (ev.flags & !SND_SEQ_EVENT_LENGTH_MASK) | SND_SEQ_EVENT_LENGTH_VARIABLE;
            ev.data.ext = snd_seq_ev_ext_t {
                len: bytes.len() as c_uint,
                ptr: bytes.as_ptr().cast_mut().cast(),
            };
        }
    }
    ev
}

/// What an event read from the sequencer holds. A SysEx's bytes are the
/// event's (`data.ext`).
///
/// # Safety
/// A variable event's `data.ext` points at `len` bytes that live as long
/// as `ev`.
unsafe fn raw_event(ev: &snd_seq_event_t) -> RawEvent<'_> {
    let kind = ev.r#type;
    let time_ns = (ev.flags & SND_SEQ_TIME_STAMP_REAL != 0).then(|| {
        // SAFETY: a real-time stamp is the union's `time`.
        nanoseconds(unsafe { ev.time.time })
    });
    let body = if kind == SND_SEQ_EVENT_SYSEX {
        let variable = ev.flags & SND_SEQ_EVENT_LENGTH_MASK == SND_SEQ_EVENT_LENGTH_VARIABLE;
        // SAFETY: a variable event's data is `ext`, copied (it is packed).
        let ext = unsafe { ev.data.ext };
        let (len, ptr) = (ext.len, ext.ptr);
        let bytes: &[u8] = if variable && !ptr.is_null() {
            // SAFETY: the caller's promise.
            unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len as usize) }
        } else {
            &[]
        };
        Body::Sysex(bytes)
    } else if is_note(kind) {
        // SAFETY: these kinds carry `snd_seq_ev_note_t`.
        let n = unsafe { ev.data.note };
        Body::Short {
            kind,
            channel: n.channel,
            param: u32::from(n.note),
            value: i32::from(n.velocity),
        }
    } else {
        // SAFETY: the other kinds are read as `snd_seq_ev_ctrl_t`, as
        // plain bytes; those that carry something else are no MIDI, and
        // `to_bytes` drops them.
        let c = unsafe { ev.data.control };
        Body::Short {
            kind,
            channel: c.channel,
            param: c.param,
            value: c.value,
        }
    };
    RawEvent {
        source: (i32::from(ev.source.client), i32::from(ev.source.port)),
        time_ns,
        body,
    }
}

impl SeqApi for AlsaSeq {
    fn client(&self) -> i32 {
        self.client
    }

    fn ports(&self) -> Vec<SeqPort> {
        self.handle.ports()
    }

    fn make_port(&mut self, name: &str, kind: PortKind) -> Result<i32, BackendError> {
        let lib = self.handle.lib;
        let cname = CString::new(name).map_err(|_| os("snd_seq_create_port", -libc::EINVAL))?;
        let info = Info::new(
            "snd_seq_port_info_malloc",
            lib.snd_seq_port_info_malloc,
            lib.snd_seq_port_info_free,
        )?;
        let caps = match kind {
            PortKind::VirtualSource => SND_SEQ_PORT_CAP_READ | SND_SEQ_PORT_CAP_SUBS_READ,
            PortKind::Output => SND_SEQ_PORT_CAP_READ | SND_SEQ_PORT_CAP_NO_EXPORT,
            PortKind::Input => SND_SEQ_PORT_CAP_WRITE | SND_SEQ_PORT_CAP_NO_EXPORT,
        };
        // SAFETY: the handle is open and the info allocated; the name is
        // copied by the setter.
        unsafe {
            (lib.snd_seq_port_info_set_name)(info.ptr, cname.as_ptr());
            (lib.snd_seq_port_info_set_capability)(info.ptr, caps);
            let kinds = SND_SEQ_PORT_TYPE_MIDI_GENERIC | SND_SEQ_PORT_TYPE_APPLICATION;
            (lib.snd_seq_port_info_set_type)(info.ptr, kinds);
            (lib.snd_seq_port_info_set_midi_channels)(info.ptr, 16);
            if kind == PortKind::Input {
                // What arrives is stamped with our queue's real time.
                (lib.snd_seq_port_info_set_timestamping)(info.ptr, 1);
                (lib.snd_seq_port_info_set_timestamp_real)(info.ptr, 1);
                (lib.snd_seq_port_info_set_timestamp_queue)(info.ptr, self.queue);
            }
            check(
                "snd_seq_create_port",
                (lib.snd_seq_create_port)(self.handle.seq, info.ptr),
            )?;
            Ok((lib.snd_seq_port_info_get_port)(info.ptr))
        }
    }

    fn connect_to(&mut self, own: i32, to: Addr) -> Result<(), BackendError> {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        // SAFETY: the handle is open.
        let r = unsafe { (lib.snd_seq_connect_to)(seq, own, to.0, to.1) };
        subscribed("snd_seq_connect_to", r)
    }

    fn connect_from(&mut self, own: i32, from: Addr) -> Result<(), BackendError> {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        // SAFETY: the handle is open.
        let r = unsafe { (lib.snd_seq_connect_from)(seq, own, from.0, from.1) };
        subscribed("snd_seq_connect_from", r)
    }

    fn disconnect_from(&mut self, own: i32, from: Addr) {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        // SAFETY: the handle is open. A subscription that is gone already
        // answers an error, which changes nothing.
        unsafe { (lib.snd_seq_disconnect_from)(seq, own, from.0, from.1) };
    }

    fn subscribed_from(&self, own: i32) -> Result<Vec<Addr>, BackendError> {
        self.subscribers(own, SND_SEQ_QUERY_SUBS_WRITE)
    }

    fn subscribed_to(&self, own: i32) -> Result<Vec<Addr>, BackendError> {
        self.subscribers(own, SND_SEQ_QUERY_SUBS_READ)
    }

    fn send(&mut self, own: i32, at_queue_ns: u64, e: &SeqEvent) -> Result<(), SendError> {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        let mut ev = event(self.client, self.queue, own, at_queue_ns, e);
        // SAFETY: the handle is open; `ev` and the SysEx bytes it borrows
        // from `e` live through the call, which copies them.
        let r = unsafe { (lib.snd_seq_event_output_direct)(seq, &mut ev) };
        if r >= 0 {
            Ok(())
        } else {
            Err(SendError::from_errno(r))
        }
    }

    fn queue_ns(&mut self) -> u64 {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        // SAFETY: the handle is open and the status allocated; the time
        // read belongs to the status.
        unsafe {
            if (lib.snd_seq_get_queue_status)(seq, self.queue, self.status.ptr) >= 0
                && let Some(t) = (lib.snd_seq_queue_status_get_real_time)(self.status.ptr).as_ref()
            {
                self.queue_ns = nanoseconds(*t);
            }
        }
        self.queue_ns
    }

    fn drop_output(&mut self) {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        // SAFETY: the handle is open.
        unsafe { (lib.snd_seq_drop_output)(seq) };
    }
}

impl SeqInput for AlsaSeq {
    fn read(&mut self) -> Result<RawEvent<'_>, ReadError> {
        let (lib, seq) = (self.handle.lib, self.handle.seq);
        let mut ev: *mut snd_seq_event_t = null_mut();
        // SAFETY: the handle is open; `ev` is a valid out-pointer.
        let r = unsafe { (lib.snd_seq_event_input)(seq, &mut ev) };
        if r < 0 {
            return Err(ReadError::from_errno(r));
        }
        // SAFETY: the event, and a SysEx's bytes after it, are in the
        // handle's input buffer until its next read, which needs
        // `&mut self` again.
        match unsafe { ev.as_ref() } {
            Some(ev) => Ok(unsafe { raw_event(ev) }),
            None => Err(ReadError::Empty),
        }
    }
}

/// Wakes a thread that waits in [`Waiter::wait`]: a pipe, which every
/// Unix has (`eventfd` is Linux's only; preflight F18).
#[derive(Debug)]
pub struct Wake {
    read: c_int,
    write: c_int,
}

/// The last OS error, as a negative errno.
fn last_errno() -> c_int {
    -std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

impl Wake {
    /// A new one.
    pub fn new() -> Result<Wake, BackendError> {
        let mut fds: [c_int; 2] = [-1; 2];
        // SAFETY: `fds` has room for the two descriptors.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(os("pipe", last_errno()));
        }
        let [read, write] = fds;
        for fd in fds {
            // SAFETY: our own open descriptors. No child inherits them;
            // neither blocks (a full pipe has woken its reader already).
            unsafe {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK);
            }
        }
        Ok(Wake { read, write })
    }

    /// Wakes the waiter, now and at every wait after.
    pub fn wake(&self) {
        let byte = [1u8];
        // SAFETY: our own open descriptor and a one-byte buffer.
        unsafe { libc::write(self.write, byte.as_ptr().cast(), 1) };
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: our own descriptors, closed once.
        unsafe {
            libc::close(self.read);
            libc::close(self.write);
        }
    }
}

/// What a wait ended with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// Input waits.
    Ready {
        /// A descriptor reports an error or a hang-up: the client is gone.
        gone: bool,
    },
    /// [`Wake::wake`] was called.
    Woken,
    /// `poll` failed (a negative errno).
    Failed(i32),
}

/// Waits for a client's input or its [`Wake`].
#[derive(Debug)]
pub struct Waiter {
    /// The client's descriptors, then the wake's.
    fds: Vec<pollfd>,
    /// Keeps the wake's descriptor open.
    _wake: Arc<Wake>,
}

impl Waiter {
    /// Waits on `fds` (a client's [`AlsaSeq::poll_fds`]) and `wake`.
    pub fn new(mut fds: Vec<pollfd>, wake: Arc<Wake>) -> Waiter {
        fds.push(pollfd {
            fd: wake.read,
            events: libc::POLLIN,
            revents: 0,
        });
        Waiter { fds, _wake: wake }
    }

    /// Blocks until input waits or the wake is called; a wake wins.
    pub fn wait(&mut self) -> Waited {
        loop {
            for f in &mut self.fds {
                f.revents = 0;
            }
            let n = self.fds.len() as libc::nfds_t;
            // SAFETY: `fds` is an array of `n`; the wake's descriptor is
            // open while `self._wake` lives.
            if unsafe { libc::poll(self.fds.as_mut_ptr(), n, -1) } < 0 {
                match last_errno() {
                    e if e == -libc::EINTR => continue,
                    e => return Waited::Failed(e),
                }
            }
            let Some((wake, seq)) = self.fds.split_last() else {
                return Waited::Woken;
            };
            if wake.revents != 0 {
                return Waited::Woken;
            }
            let bad = libc::POLLERR | libc::POLLHUP | libc::POLLNVAL;
            let gone = seq.iter().any(|f| f.revents & bad != 0);
            if seq.iter().any(|f| f.revents != 0) {
                return Waited::Ready { gone };
            }
        }
    }
}

/// A sequencer in memory, for the tests.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use crate::seq::event::Body;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// One sent event: our port, its queue time, the event.
    pub(crate) type Sent = (i32, u64, SeqEvent);

    /// The host clock the tests move, shared with the fake's queue.
    #[derive(Debug, Clone, Default)]
    pub(crate) struct Clock(Arc<AtomicU64>);

    impl Clock {
        pub(crate) fn at(ns: u64) -> Clock {
            Clock(Arc::new(AtomicU64::new(ns)))
        }
        pub(crate) fn now(&self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
        pub(crate) fn set(&self, ns: u64) {
            self.0.store(ns, Ordering::Relaxed);
        }
        pub(crate) fn advance(&self, ns: u64) {
            self.0.fetch_add(ns, Ordering::Relaxed);
        }
    }

    /// The sequencer: its ports, subscriptions and what was sent.
    #[derive(Debug)]
    pub(crate) struct FakeSeq {
        pub(crate) client: i32,
        pub(crate) ports: Vec<SeqPort>,
        /// (our port, the other port): we read from it.
        pub(crate) from: Vec<(i32, Addr)>,
        /// (our port, the other port): it reads from us.
        pub(crate) to: Vec<(i32, Addr)>,
        pub(crate) sent: Vec<Sent>,
        /// The events `drop_output` removed.
        pub(crate) dropped: Vec<Sent>,
        /// Every subscribe and unsubscribe, in order.
        pub(crate) calls: Vec<String>,
        /// Sends from these ports answer `Again`, as many times as said.
        pub(crate) busy: Vec<(i32, usize)>,
        /// Queries of the subscriptions fail.
        pub(crate) queries_fail: bool,
        pub(crate) clock: Clock,
        /// The queue started at this host time.
        pub(crate) queue_start: u64,
        /// Added to every queue reading (the two clocks drift apart a
        /// little between readings).
        pub(crate) skew: i64,
    }

    impl FakeSeq {
        /// Client 128 with a clock at 1 s whose queue started at 0.5 s.
        pub(crate) fn new() -> FakeSeq {
            FakeSeq {
                client: 128,
                ports: Vec::new(),
                from: Vec::new(),
                to: Vec::new(),
                sent: Vec::new(),
                dropped: Vec::new(),
                calls: Vec::new(),
                busy: Vec::new(),
                queries_fail: false,
                clock: Clock::at(1_000_000_000),
                queue_start: 500_000_000,
                skew: 0,
            }
        }

        /// The queue time of host time `ns`.
        pub(crate) fn queue_at(&self, ns: u64) -> u64 {
            (ns - self.queue_start).saturating_add_signed(self.skew)
        }

        /// Adds another client's port.
        pub(crate) fn plug(&mut self, client: i32, port: i32, names: (&str, &str), way: &str) {
            self.ports.push(SeqPort {
                client,
                port,
                client_name: names.0.to_string(),
                port_name: names.1.to_string(),
                source: way.contains('r'),
                destination: way.contains('w'),
                no_export: way.contains('x'),
            });
        }

        /// Removes a port, and its subscriptions with it, as the kernel
        /// does.
        pub(crate) fn unplug(&mut self, addr: Addr) {
            self.ports.retain(|p| p.addr() != addr);
            self.from.retain(|(_, a)| *a != addr);
            self.to.retain(|(_, a)| *a != addr);
        }

        /// What was sent from our port `own`.
        pub(crate) fn sent_from(&self, own: i32) -> Vec<(u64, SeqEvent)> {
            self.sent
                .iter()
                .filter(|(o, _, _)| *o == own)
                .map(|(_, at, e)| (*at, e.clone()))
                .collect()
        }

        fn present(&self, a: Addr) -> Result<(), BackendError> {
            match self.ports.iter().any(|p| p.addr() == a) {
                true => Ok(()),
                false => Err(BackendError::Os {
                    call: "snd_seq_subscribe_port",
                    status: -libc::ENOENT,
                }),
            }
        }
    }

    impl SeqApi for FakeSeq {
        fn client(&self) -> i32 {
            self.client
        }

        fn ports(&self) -> Vec<SeqPort> {
            self.ports.clone()
        }

        fn make_port(&mut self, name: &str, kind: PortKind) -> Result<i32, BackendError> {
            let port = self
                .ports
                .iter()
                .filter(|p| p.client == self.client)
                .count() as i32;
            self.ports.push(SeqPort {
                client: self.client,
                port,
                client_name: "VizDAW".into(),
                port_name: name.into(),
                source: kind != PortKind::Input,
                destination: kind == PortKind::Input,
                no_export: kind != PortKind::VirtualSource,
            });
            Ok(port)
        }

        fn connect_to(&mut self, own: i32, to: Addr) -> Result<(), BackendError> {
            self.present(to)?;
            self.calls.push(format!("to {own} {to:?}"));
            if !self.to.contains(&(own, to)) {
                self.to.push((own, to));
            }
            Ok(())
        }

        fn connect_from(&mut self, own: i32, from: Addr) -> Result<(), BackendError> {
            self.present(from)?;
            self.calls.push(format!("from {own} {from:?}"));
            if !self.from.contains(&(own, from)) {
                self.from.push((own, from));
            }
            Ok(())
        }

        fn disconnect_from(&mut self, own: i32, from: Addr) {
            self.calls.push(format!("off {own} {from:?}"));
            self.from.retain(|s| *s != (own, from));
        }

        fn subscribed_from(&self, own: i32) -> Result<Vec<Addr>, BackendError> {
            if self.queries_fail {
                return Err(BackendError::Os {
                    call: "snd_seq_query_port_subscribers",
                    status: -libc::EIO,
                });
            }
            let mine = self.from.iter().filter(|(o, _)| *o == own);
            Ok(mine.map(|(_, a)| *a).collect())
        }

        fn subscribed_to(&self, own: i32) -> Result<Vec<Addr>, BackendError> {
            let mine = self.to.iter().filter(|(o, _)| *o == own);
            Ok(mine.map(|(_, a)| *a).collect())
        }

        fn send(&mut self, own: i32, at_queue_ns: u64, e: &SeqEvent) -> Result<(), SendError> {
            if let Some((_, n)) = self.busy.iter_mut().find(|(o, n)| *o == own && *n > 0) {
                *n -= 1;
                return Err(SendError::Again);
            }
            self.sent.push((own, at_queue_ns, e.clone()));
            Ok(())
        }

        fn queue_ns(&mut self) -> u64 {
            self.queue_at(self.clock.now())
        }

        /// What the queue has not played (stamped now or later) goes, and
        /// the pool is empty.
        fn drop_output(&mut self) {
            let now = self.queue_ns();
            let (gone, kept) = std::mem::take(&mut self.sent)
                .into_iter()
                .partition(|(_, at, _)| *at >= now);
            self.sent = kept;
            self.dropped.extend::<Vec<Sent>>(gone);
            self.busy.clear();
        }
    }

    /// An event read: its source, queue time and what it is.
    type Event = (Addr, Option<u64>, SeqEvent);

    /// Events as the listener's client reads them.
    #[derive(Debug, Default)]
    pub(crate) struct FakeInput {
        /// What the next reads answer: (source, queue time, event), or an
        /// error.
        next: VecDeque<Result<Event, ReadError>>,
        current: Option<Event>,
    }

    impl FakeInput {
        pub(crate) fn push(&mut self, from: Addr, time_ns: u64, e: SeqEvent) {
            self.next.push_back(Ok((from, Some(time_ns), e)));
        }
        pub(crate) fn fail(&mut self, e: ReadError) {
            self.next.push_back(Err(e));
        }
    }

    impl SeqInput for FakeInput {
        fn read(&mut self) -> Result<RawEvent<'_>, ReadError> {
            match self.next.pop_front() {
                None => Err(ReadError::Empty),
                Some(Err(e)) => Err(e),
                Some(Ok(c)) => {
                    let (source, time_ns, e) = &*self.current.insert(c);
                    let body = match e {
                        SeqEvent::Short {
                            kind,
                            channel,
                            param,
                            value,
                        } => Body::Short {
                            kind: *kind,
                            channel: *channel,
                            param: *param,
                            value: *value,
                        },
                        SeqEvent::Sysex(b) => Body::Sysex(b),
                    };
                    Ok(RawEvent {
                        source: *source,
                        time_ns: *time_ns,
                        body,
                    })
                }
            }
        }
    }

    #[test]
    fn errors_by_their_numbers() {
        assert_eq!(SendError::from_errno(-libc::EAGAIN), SendError::Again);
        assert_eq!(SendError::from_errno(-libc::EINTR), SendError::Again);
        assert_eq!(
            SendError::from_errno(-libc::ENOMEM),
            SendError::Failed(-libc::ENOMEM)
        );
        assert_eq!(ReadError::from_errno(-libc::EAGAIN), ReadError::Empty);
        assert_eq!(ReadError::from_errno(-libc::EINTR), ReadError::Empty);
        assert_eq!(ReadError::from_errno(-libc::ENOSPC), ReadError::Overflow);
        assert_eq!(
            ReadError::from_errno(-libc::ENODEV),
            ReadError::Failed(-libc::ENODEV)
        );
    }

    #[test]
    fn own_clients_are_listed_while_they_live() {
        let a = OwnClient::register(9001);
        let b = OwnClient::register(9002);
        assert!(own_clients().contains(&9001) && own_clients().contains(&9002));
        drop(a);
        assert!(!own_clients().contains(&9001));
        assert!(own_clients().contains(&9002));
        drop(b);
        assert!(!own_clients().contains(&9002));
    }
}

#[cfg(test)]
mod alsa_tests {
    use super::*;
    use crate::seq::event::kind;
    use std::time::{Duration, Instant};

    #[test]
    fn a_missing_library_is_unavailable() {
        let err = AlsaSeq::open_with(Err(ffi::NO_LIBRARY), DEVICE, "VizDAW Test").unwrap_err();
        let why = "the ALSA sequencer is not available (libasound.so.2 is not installed)";
        assert_eq!(err, BackendError::Unavailable(why.into()));
    }

    fn read_back(ev: &snd_seq_event_t) -> (u8, u8, u8, (u8, u8), SeqEvent) {
        // SAFETY: a SysEx's bytes are the test's, alive through the call.
        let raw = unsafe { raw_event(ev) };
        assert_eq!(raw.source, (130, 3));
        let body = match raw.body {
            Body::Short {
                kind,
                channel,
                param,
                value,
            } => SeqEvent::Short {
                kind,
                channel,
                param,
                value,
            },
            Body::Sysex(b) => SeqEvent::Sysex(b.to_vec()),
        };
        assert_eq!(raw.time_ns, Some(2_500_000_001));
        let dest = (ev.dest.client, ev.dest.port);
        (ev.r#type, ev.flags, ev.queue, dest, body)
    }

    #[test]
    fn events_go_to_the_subscribers_at_a_real_time_on_our_queue() {
        let short = |kind, channel, param, value| SeqEvent::Short {
            kind,
            channel,
            param,
            value,
        };
        let sysex = SeqEvent::Sysex(vec![0xF0, 1, 2, 3, 0xF7]);
        let cases = [
            short(kind::NOTEON, 3, 60, 100),
            short(kind::NOTEOFF, 0, 61, 0),
            short(kind::KEYPRESS, 15, 62, 7),
            short(kind::CONTROLLER, 2, 64, 127),
            short(kind::PITCHBEND, 1, 0, -8192),
            short(kind::PGMCHANGE, 9, 0, 5),
            sysex.clone(),
        ];
        for e in cases {
            let ev = event(130, 4, 3, 2_500_000_001, &e);
            let (t, flags, queue, dest, back) = read_back(&ev);
            let fixed = !matches!(e, SeqEvent::Sysex(_));
            let length = match fixed {
                true => SND_SEQ_EVENT_LENGTH_FIXED,
                false => SND_SEQ_EVENT_LENGTH_VARIABLE,
            };
            assert_eq!(
                flags,
                SND_SEQ_TIME_STAMP_REAL | SND_SEQ_TIME_MODE_ABS | length
            );
            assert_eq!(queue, 4);
            assert_eq!(dest, (SND_SEQ_ADDRESS_SUBSCRIBERS, SND_SEQ_ADDRESS_UNKNOWN));
            if fixed {
                assert_ne!(t, SND_SEQ_EVENT_SYSEX);
            } else {
                assert_eq!(t, SND_SEQ_EVENT_SYSEX);
            }
            assert_eq!(back, e);
        }
        // A note fills `snd_seq_ev_note_t`, and the rest of the data is 0.
        let ev = event(130, 4, 3, 0, &short(kind::NOTEON, 3, 60, 100));
        // SAFETY: plain bytes of the union, all set by `event`.
        let c = unsafe { ev.data.control };
        assert_eq!((c.channel, c.unused, c.value), (3, [60, 100, 0], 0));
        // SAFETY: as above.
        assert_eq!(unsafe { ev.data.note }.note, 60);
    }

    #[test]
    fn a_wake_ends_the_wait() {
        let wake = Arc::new(Wake::new().unwrap());
        let mut waiter = Waiter::new(Vec::new(), Arc::clone(&wake));
        let start = Instant::now();
        let t = std::thread::spawn(move || waiter.wait());
        std::thread::sleep(Duration::from_millis(20));
        wake.wake();
        assert_eq!(t.join().unwrap(), Waited::Woken);
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn input_ends_the_wait_and_a_wake_wins() {
        // A pipe stands in for the client's descriptor.
        let input = Wake::new().unwrap();
        let fds = vec![pollfd {
            fd: input.read,
            events: libc::POLLIN,
            revents: 0,
        }];
        let wake = Arc::new(Wake::new().unwrap());
        let mut waiter = Waiter::new(fds, Arc::clone(&wake));
        input.wake();
        assert_eq!(waiter.wait(), Waited::Ready { gone: false });
        wake.wake();
        assert_eq!(waiter.wait(), Waited::Woken);
    }
}
