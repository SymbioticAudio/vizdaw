//! A connection to a PipeWire daemon, on a thread loop of its own: the
//! registry's nodes and ports, the `default` metadata, the rate and block the
//! `settings` metadata forces (read only), the daemon's errors, and the links
//! we make.
//!
//! What the callbacks keep is touched only with the loop locked: they run on
//! the loop's thread, which holds the lock, and everything else takes it
//! through [`Connection::lock`]. No lock of ours is held while the loop's is
//! waited for, and the state is never borrowed across a call into the
//! library (which may call back at once). [`Alarms`] is read without a lock.

use super::ffi::{
    Lib, PW_ID_CORE, PW_LINK_STATE_ACTIVE, PW_LINK_STATE_ERROR, PW_TYPE_INTERFACE_Link,
    PW_TYPE_INTERFACE_Metadata, PW_TYPE_INTERFACE_Node, PW_TYPE_INTERFACE_Port, PW_VERSION_LINK,
    PW_VERSION_METADATA, core_add_listener, core_create_object, core_get_registry, core_sync,
    hook_remove, link_add_listener, metadata_add_listener, parse_version, pw_context, pw_core,
    pw_core_events, pw_core_info, pw_link_events, pw_link_info, pw_link_state, pw_metadata_events,
    pw_properties, pw_proxy, pw_proxy_events, pw_registry_events, pw_thread_loop,
    registry_add_listener, registry_bind, spa_callbacks, spa_dict, spa_dict_item, spa_hook,
    spa_list,
};
use super::graph::{DEFAULT_SOURCE, GraphEvent, GraphModel, Props};
use core_engine::error::BackendError;
use libc::{c_char, c_int, c_void, timespec};
use std::cell::{Cell, RefCell, UnsafeCell};
use std::ffi::{CStr, CString};
use std::ptr::{self, NonNull, null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// No daemon answers.
pub const NOT_RUNNING: &str = "PipeWire is not running. VizDAW's live audio on Linux needs it. \
                               VIZDAW_AUDIO=offline starts VizDAW without an audio device.";

/// The core name of the tests' private daemon (`testing`). With its remote
/// set, a daemon of another name is refused before anything is made there.
pub const PRIVATE_CORE: &str = "vizdaw-test";

/// Linux's `ETIMEDOUT` as PipeWire returns it, the same on every build.
pub const TIMED_OUT: i32 = -110;

/// The first version whose own client configuration makes the data thread
/// real-time; older ones need `client-rt.conf` for it.
const RT_BY_DEFAULT: (u32, u32, u32) = (1, 3, 81);

/// Whether a library of this version needs `client-rt.conf`.
pub fn needs_rt_config(version: (u32, u32, u32)) -> bool {
    version < RT_BY_DEFAULT
}

/// The tests' private daemon, when there is one: its socket's whole path.
fn private_remote() -> Option<&'static CStr> {
    #[cfg(feature = "test-daemon")]
    {
        crate::testing::remote()
    }
    #[cfg(not(feature = "test-daemon"))]
    {
        None
    }
}

/// What the callbacks tell the backend, read without a lock.
#[derive(Debug, Default)]
pub struct Alarms {
    /// A device in use went away, or the daemon or our node failed.
    pub lost: AtomicBool,
    /// The default output is another than the one followed.
    pub default_changed: AtomicBool,
    /// The input followed with no device chosen now resolves to another
    /// device (the default input changed; B-024 review I1).
    pub default_input_changed: AtomicBool,
}

/// What the callbacks keep, with the loop locked.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The devices and ports.
    pub graph: GraphModel,
    /// The daemon's core name.
    pub core_name: Option<String>,
    /// The last round trip that came back.
    done: Option<c_int>,
    /// The daemon's errors: the proxy, the result and the text.
    pub errors: Vec<(u32, c_int, String)>,
    /// Device nodes whose removal is a lost device.
    pub watched: Vec<u32>,
    /// The output's `uid` while the default is followed.
    pub follow: Option<String>,
    /// While input with no device chosen follows the default input: the
    /// output's `uid` and the linked input's (`None`: none linked).
    pub follow_input: Option<(String, Option<String>)>,
    /// What the system forces on every node.
    pub forced: Forced,
}

/// The rate and the block the daemon's `settings` metadata forces on every
/// node (`clock.force-rate`, `clock.force-quantum`), whatever a node asks
/// for; `None`: not forced. Only read: VizDAW never sets them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Forced {
    /// Frames per second.
    pub rate: Option<u32>,
    /// Frames per cycle.
    pub block: Option<u32>,
}

impl Forced {
    /// A property of the metadata's subject 0 is `value` (`None`: gone); no
    /// key: every property is gone. 0 forces nothing.
    pub fn apply(&mut self, key: Option<&str>, value: Option<&str>) {
        let n = value
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|n| *n > 0);
        match key {
            None => *self = Forced::default(),
            Some("clock.force-rate") => self.rate = n,
            Some("clock.force-quantum") => self.block = n,
            Some(_) => {}
        }
    }
}

/// A daemon's error as ours: the core's broken connection is a daemon that
/// is gone.
pub(crate) fn error_of(id: u32, res: c_int) -> BackendError {
    if id == PW_ID_CORE && res == -libc::EPIPE {
        BackendError::Unavailable(NOT_RUNNING.to_owned())
    } else {
        BackendError::Os {
            call: "pipewire",
            status: res,
        }
    }
}

/// A hook that listens to nothing yet.
pub(crate) fn blank_hook() -> spa_hook {
    spa_hook {
        link: spa_list {
            next: null_mut(),
            prev: null_mut(),
        },
        cb: spa_callbacks {
            funcs: null(),
            data: null_mut(),
        },
        removed: None,
        r#priv: null_mut(),
    }
}

/// Gives `f` a dict of `items`, which lives through the call; an item with a
/// NUL is left out.
fn with_dict<T>(items: &[(&str, &str)], f: impl FnOnce(&spa_dict) -> T) -> T {
    let owned: Vec<(CString, CString)> = items
        .iter()
        .filter_map(|(k, v)| Some((CString::new(*k).ok()?, CString::new(*v).ok()?)))
        .collect();
    let items: Vec<spa_dict_item> = owned
        .iter()
        .map(|(k, v)| spa_dict_item {
            key: k.as_ptr(),
            value: v.as_ptr(),
        })
        .collect();
    f(&spa_dict {
        flags: 0,
        n_items: u32::try_from(items.len()).unwrap_or(0),
        items: items.as_ptr(),
    })
}

/// New properties from `items`; null when the library can't make them.
///
/// # Safety
/// `lib` is initialised.
pub(crate) unsafe fn properties(lib: &Lib, items: &[(&str, &str)]) -> *mut pw_properties {
    // SAFETY: the dict lives through the call, which copies it.
    with_dict(items, |dict| unsafe { (lib.pw_properties_new_dict)(dict) })
}

/// Wakes whoever waits on the loop. Not for the real-time thread.
///
/// # Safety
/// `tloop` is live; called on its thread, which holds its lock.
pub(crate) unsafe fn signal(lib: &Lib, tloop: *mut pw_thread_loop) {
    // SAFETY: the caller's.
    unsafe { (lib.pw_thread_loop_signal)(tloop, false) };
}

/// A text of the library's.
///
/// # Safety
/// `p` is null or a NUL-terminated text that lives through the call.
unsafe fn text(p: *const c_char) -> Option<String> {
    // SAFETY: the caller's.
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// A dict's items.
///
/// # Safety
/// `dict` is null or valid through the call.
unsafe fn props_of(dict: *const spa_dict) -> Props {
    let mut props = Props::new();
    // SAFETY: the caller's.
    let Some(dict) = (unsafe { dict.as_ref() }) else {
        return props;
    };
    if dict.items.is_null() {
        return props;
    }
    for k in 0..dict.n_items as usize {
        // SAFETY: `n_items` items follow `items`; each text is NUL-terminated.
        let item = unsafe { &*dict.items.add(k) };
        // SAFETY: as above.
        if let (Some(key), Some(value)) = unsafe { (text(item.key), text(item.value)) } {
            props.insert(key, value);
        }
    }
    props
}

/// A proxy of ours, a listener on its object's events and one on its own end.
/// It stays where it is until it is released.
pub(crate) struct Proxy {
    ptr: Cell<*mut pw_proxy>,
    /// The object's events (registry, metadata, link).
    events: UnsafeCell<spa_hook>,
    /// The proxy's own.
    own: UnsafeCell<spa_hook>,
}

impl Proxy {
    fn new() -> Proxy {
        Proxy {
            ptr: Cell::new(null_mut()),
            events: UnsafeCell::new(blank_hook()),
            own: UnsafeCell::new(blank_hook()),
        }
    }

    /// Takes `ptr`, and notes when the library ends it.
    ///
    /// # Safety
    /// The loop is locked; `ptr` is live; `self` stays in place until
    /// `release` or the end of the proxy.
    unsafe fn adopt(&self, lib: &Lib, ptr: *mut pw_proxy) {
        self.ptr.set(ptr);
        let data = ptr::from_ref(self).cast_mut().cast::<c_void>();
        // SAFETY: the caller's; the table is static.
        unsafe { (lib.pw_proxy_add_listener)(ptr, self.own.get(), &PROXY_EVENTS, data) };
    }

    /// Ends the proxy, if the library has not.
    ///
    /// # Safety
    /// The loop is locked or stopped.
    unsafe fn release(&self, lib: &Lib) {
        let ptr = self.ptr.replace(null_mut());
        if !ptr.is_null() {
            // SAFETY: the proxy is live, so both hooks are on its lists or
            // were never added.
            unsafe {
                hook_remove(self.events.get());
                hook_remove(self.own.get());
                (lib.pw_proxy_destroy)(ptr);
            }
        }
    }
}

static PROXY_EVENTS: pw_proxy_events = pw_proxy_events {
    destroy: Some(on_proxy_destroy),
    ..pw_proxy_events::EMPTY
};

/// The library ends a proxy (at a disconnect): its lists go with it.
unsafe extern "C" fn on_proxy_destroy(data: *mut c_void) {
    // SAFETY: `adopt` passed its `Proxy`, which outlives the proxy.
    let proxy = unsafe { &*data.cast::<Proxy>() };
    // SAFETY: both hooks are on the proxy's lists, still whole; a hook may
    // leave its list in its own callback.
    unsafe {
        hook_remove(proxy.events.get());
        hook_remove(proxy.own.get());
    }
    proxy.ptr.set(null_mut());
}

/// What the core's, the registry's and the metadata's listeners share.
struct Shared {
    lib: &'static Lib,
    tloop: *mut pw_thread_loop,
    core_hook: UnsafeCell<spa_hook>,
    registry: Proxy,
    metadata: Proxy,
    settings: Proxy,
    state: RefCell<State>,
    alarms: Arc<Alarms>,
}

impl Shared {
    /// Changes the state in a callback, and wakes the waiting.
    fn update(&self, f: impl FnOnce(&mut State)) {
        // Never busy: nothing holds the state across a call into the library.
        if let Ok(mut state) = self.state.try_borrow_mut() {
            f(&mut state);
        }
        // SAFETY: a callback runs on the loop's thread, with its lock.
        unsafe { signal(self.lib, self.tloop) };
    }
}

static CORE_EVENTS: pw_core_events = pw_core_events {
    info: Some(on_core_info),
    done: Some(on_core_done),
    error: Some(on_core_error),
    ..pw_core_events::EMPTY
};

static REGISTRY_EVENTS: pw_registry_events = pw_registry_events {
    global: Some(on_global),
    global_remove: Some(on_global_remove),
    ..pw_registry_events::EMPTY
};

static METADATA_EVENTS: pw_metadata_events = pw_metadata_events {
    property: Some(on_property),
    ..pw_metadata_events::EMPTY
};

static SETTINGS_EVENTS: pw_metadata_events = pw_metadata_events {
    property: Some(on_setting),
    ..pw_metadata_events::EMPTY
};

static LINK_EVENTS: pw_link_events = pw_link_events {
    info: Some(on_link_info),
    ..pw_link_events::EMPTY
};

/// # Safety
/// `data` is the connection's `Shared`, which outlives its listeners.
unsafe fn shared<'a>(data: *mut c_void) -> &'a Shared {
    // SAFETY: the caller's.
    unsafe { &*data.cast::<Shared>() }
}

unsafe extern "C" fn on_core_info(data: *mut c_void, info: *const pw_core_info) {
    // SAFETY: the library passes what we gave it, and a valid info or null.
    let (shared, info) = unsafe { (shared(data), info.as_ref()) };
    // SAFETY: the info's texts live through the call.
    let name = info.and_then(|i| unsafe { text(i.name) });
    shared.update(|s| {
        if name.is_some() {
            s.core_name = name;
        }
    });
}

unsafe extern "C" fn on_core_done(data: *mut c_void, id: u32, seq: c_int) {
    // SAFETY: the library passes what we gave it.
    let shared = unsafe { shared(data) };
    if id == PW_ID_CORE {
        shared.update(|s| s.done = Some(seq));
    }
}

unsafe extern "C" fn on_core_error(
    data: *mut c_void,
    id: u32,
    _seq: c_int,
    res: c_int,
    message: *const c_char,
) {
    // SAFETY: the library passes what we gave it, and a text or null.
    let (shared, message) = unsafe { (shared(data), text(message)) };
    shared.alarms.lost.store(true, Ordering::Relaxed);
    shared.update(|s| s.errors.push((id, res, message.unwrap_or_default())));
}

unsafe extern "C" fn on_global(
    data: *mut c_void,
    id: u32,
    _permissions: u32,
    kind: *const c_char,
    _version: u32,
    props: *const spa_dict,
) {
    // SAFETY: the library passes what we gave it, a type and the props.
    let (shared, props) = unsafe { (shared(data), props_of(props)) };
    if kind.is_null() {
        return;
    }
    // SAFETY: a type is a NUL-terminated text.
    let kind = unsafe { CStr::from_ptr(kind) };
    let event = if kind == PW_TYPE_INTERFACE_Node {
        GraphEvent::Node { id, props }
    } else if kind == PW_TYPE_INTERFACE_Port {
        GraphEvent::Port { id, props }
    } else if kind == PW_TYPE_INTERFACE_Metadata {
        let (proxy, events) = match props.get("metadata.name").map(String::as_str) {
            Some("default") => (&shared.metadata, &METADATA_EVENTS),
            Some("settings") => (&shared.settings, &SETTINGS_EVENTS),
            _ => return,
        };
        // SAFETY: on the loop's thread, with its lock; the registry is live
        // while it calls us.
        unsafe { bind_metadata(shared, id, proxy, events) };
        return;
    } else {
        return;
    };
    shared.update(|s| s.graph.apply(event));
}

/// Listens to metadata `id` through `proxy`, the first one of its name
/// there is.
///
/// # Safety
/// The loop is locked and the registry live; `proxy` is one of `shared`'s.
unsafe fn bind_metadata(
    shared: &Shared,
    id: u32,
    proxy: &Proxy,
    events: &'static pw_metadata_events,
) {
    let registry = shared.registry.ptr.get();
    if !proxy.ptr.get().is_null() || registry.is_null() {
        return;
    }
    // SAFETY: the caller's.
    let bound = unsafe {
        registry_bind(
            registry.cast(),
            id,
            PW_TYPE_INTERFACE_Metadata,
            PW_VERSION_METADATA,
        )
    };
    if bound.is_null() {
        return;
    }
    let data = ptr::from_ref(shared).cast_mut().cast::<c_void>();
    // SAFETY: `Shared`, and the proxy in it, stay in place until the proxy is
    // released.
    unsafe {
        proxy.adopt(shared.lib, bound);
        metadata_add_listener(bound.cast(), proxy.events.get(), events, data);
    }
}

unsafe extern "C" fn on_global_remove(data: *mut c_void, id: u32) {
    // SAFETY: the library passes what we gave it.
    let shared = unsafe { shared(data) };
    shared.update(|s| {
        s.graph.apply(GraphEvent::Removed(id));
        if s.watched.contains(&id) {
            shared.alarms.lost.store(true, Ordering::Relaxed);
        }
    });
}

const DEFAULT_SINK: &str = "default.audio.sink";

unsafe extern "C" fn on_property(
    data: *mut c_void,
    subject: u32,
    key: *const c_char,
    _kind: *const c_char,
    value: *const c_char,
) -> c_int {
    // SAFETY: the library passes what we gave it, and texts or null.
    let (shared, key, value) = unsafe { (shared(data), text(key), text(value)) };
    if subject != PW_ID_CORE {
        return 0;
    }
    // No key: every property is gone, the default input's too.
    let cleared = key.is_none();
    let key = key.unwrap_or_else(|| DEFAULT_SINK.to_owned());
    let sink = key == DEFAULT_SINK;
    let source = cleared || key == DEFAULT_SOURCE;
    shared.update(|s| {
        if cleared {
            s.graph.apply(GraphEvent::Default {
                key: DEFAULT_SOURCE.to_owned(),
                value: None,
            });
        }
        s.graph.apply(GraphEvent::Default { key, value });
        let now = s.graph.default_output().map(|d| d.uid);
        if sink && s.follow.is_some() && now != s.follow {
            shared.alarms.default_changed.store(true, Ordering::Relaxed);
        }
        let moved = s
            .follow_input
            .as_ref()
            .is_some_and(|(out, linked)| s.graph.input_moved(out, linked.as_deref()));
        if source && moved {
            shared
                .alarms
                .default_input_changed
                .store(true, Ordering::Relaxed);
        }
    });
    0
}

/// A property of the `settings` metadata: what the system forces.
unsafe extern "C" fn on_setting(
    data: *mut c_void,
    subject: u32,
    key: *const c_char,
    _kind: *const c_char,
    value: *const c_char,
) -> c_int {
    // SAFETY: the library passes what we gave it, and texts or null.
    let (shared, key, value) = unsafe { (shared(data), text(key), text(value)) };
    if subject == PW_ID_CORE {
        shared.update(|s| s.forced.apply(key.as_deref(), value.as_deref()));
    }
    0
}

/// A link we made, and its state.
struct LinkProxy {
    lib: &'static Lib,
    tloop: *mut pw_thread_loop,
    proxy: Proxy,
    state: Cell<pw_link_state>,
}

unsafe extern "C" fn on_link_info(data: *mut c_void, info: *const pw_link_info) {
    // SAFETY: `link` passed its `LinkProxy`, which outlives the proxy; the
    // info is valid or null.
    let (link, info) = unsafe { (&*data.cast::<LinkProxy>(), info.as_ref()) };
    if let Some(info) = info {
        link.state.set(info.state);
    }
    // SAFETY: on the loop's thread, with its lock.
    unsafe { signal(link.lib, link.tloop) };
}

/// A connection to the daemon. Dropping it ends what it made; a stream
/// whose filter can't be destroyed leaks it instead.
pub(crate) struct Connection {
    lib: &'static Lib,
    tloop: *mut pw_thread_loop,
    context: *mut pw_context,
    core: Cell<*mut pw_core>,
    shared: NonNull<Shared>,
    links: RefCell<Vec<NonNull<LinkProxy>>>,
    running: Cell<bool>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection").finish_non_exhaustive()
    }
}

impl Connection {
    /// Connects to the daemon (the tests' private one when it is set), and
    /// reads its registry and `default` metadata, by `deadline`.
    pub fn connect(deadline: Instant) -> Result<Connection, BackendError> {
        Connection::connect_to(super::ffi::lib(), deadline)
    }

    /// The same with this library.
    pub fn connect_to(
        lib: Result<&'static Lib, &'static str>,
        deadline: Instant,
    ) -> Result<Connection, BackendError> {
        let lib = lib.map_err(|t| BackendError::Unavailable(t.to_owned()))?;
        // SAFETY: `lib` is initialised; each object is checked before use and
        // the connection's `Drop` ends what was made.
        unsafe {
            let tloop = (lib.pw_thread_loop_new)(c"vizdaw-pipewire".as_ptr(), null());
            if tloop.is_null() {
                return Err(BackendError::Os {
                    call: "pw_thread_loop_new",
                    status: -1,
                });
            }
            let version = CStr::from_ptr((lib.pw_get_library_version)()).to_string_lossy();
            let rt = parse_version(&version).is_some_and(needs_rt_config);
            let config: &[(&str, &str)] = if rt {
                &[("config.name", "client-rt.conf")]
            } else {
                &[]
            };
            let loop_ = (lib.pw_thread_loop_get_loop)(tloop);
            let context = (lib.pw_context_new)(loop_, properties(lib, config), 0);
            if context.is_null() {
                (lib.pw_thread_loop_destroy)(tloop);
                return Err(BackendError::Os {
                    call: "pw_context_new",
                    status: -1,
                });
            }
            let shared = Box::new(Shared {
                lib,
                tloop,
                core_hook: UnsafeCell::new(blank_hook()),
                registry: Proxy::new(),
                metadata: Proxy::new(),
                settings: Proxy::new(),
                state: RefCell::default(),
                alarms: Arc::default(),
            });
            let conn = Connection {
                lib,
                tloop,
                context,
                core: Cell::new(null_mut()),
                shared: NonNull::from(Box::leak(shared)),
                links: RefCell::default(),
                running: Cell::new(false),
            };
            if (lib.pw_thread_loop_start)(tloop) < 0 {
                return Err(BackendError::Os {
                    call: "pw_thread_loop_start",
                    status: -1,
                });
            }
            conn.running.set(true);
            conn.lock().greet(deadline)?;
            Ok(conn)
        }
    }

    fn shared(&self) -> &Shared {
        // SAFETY: freed only in `drop`.
        unsafe { self.shared.as_ref() }
    }

    /// The library.
    pub fn lib(&self) -> &'static Lib {
        self.lib
    }

    /// The thread loop, for a listener to wake its waiters.
    pub fn thread_loop(&self) -> *mut pw_thread_loop {
        self.tloop
    }

    /// The core; null before `connect` made it.
    pub fn core(&self) -> *mut pw_core {
        self.core.get()
    }

    /// What the callbacks tell without a lock.
    pub fn alarms(&self) -> &Arc<Alarms> {
        &self.shared().alarms
    }

    /// Locks the loop until the guard goes.
    pub fn lock(&self) -> Locked<'_> {
        // SAFETY: the loop is live until `drop`.
        unsafe { (self.lib.pw_thread_loop_lock)(self.tloop) };
        Locked { conn: self }
    }

    /// Stops the loop's thread: no callback but the real-time one runs after
    /// it. Never with the loop locked.
    pub fn stop_loop(&self) {
        if self.running.replace(false) {
            // SAFETY: started by `connect`, and not locked by us.
            unsafe { (self.lib.pw_thread_loop_stop)(self.tloop) };
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop_loop();
        let lib = self.lib;
        // SAFETY: the loop's thread is stopped, so nothing else uses these;
        // each is ended once, the listeners before what they listen to.
        unsafe {
            for link in self.links.get_mut().drain(..) {
                link.as_ref().proxy.release(lib);
                drop(Box::from_raw(link.as_ptr()));
            }
            let shared = self.shared.as_ref();
            shared.metadata.release(lib);
            shared.settings.release(lib);
            shared.registry.release(lib);
            let core = self.core.get();
            if !core.is_null() {
                hook_remove(shared.core_hook.get());
                (lib.pw_core_disconnect)(core);
            }
            (lib.pw_context_destroy)(self.context);
            (lib.pw_thread_loop_destroy)(self.tloop);
            drop(Box::from_raw(self.shared.as_ptr()));
        }
    }
}

/// The loop, locked.
pub(crate) struct Locked<'a> {
    conn: &'a Connection,
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: locked by `lock`.
        unsafe { (self.conn.lib.pw_thread_loop_unlock)(self.conn.tloop) };
    }
}

impl Locked<'_> {
    /// The connection that is locked.
    pub fn connection(&self) -> &Connection {
        self.conn
    }

    /// Reads or changes the callbacks' state. `f` never calls the library.
    pub fn with_state<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.conn.shared().state.borrow_mut())
    }

    /// Waits, the loop unlocked meanwhile, until `done` says so; an error of
    /// the daemon or `done`'s own ends it, and so does the deadline, with
    /// `call` timed out.
    pub fn wait_for(
        &self,
        deadline: Instant,
        call: &'static str,
        mut done: impl FnMut(&Self) -> Result<bool, BackendError>,
    ) -> Result<(), BackendError> {
        loop {
            let error = self.with_state(|s| s.errors.first().map(|(id, res, _)| (*id, *res)));
            if let Some((id, res)) = error {
                return Err(error_of(id, res));
            }
            if done(self)? {
                return Ok(());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(BackendError::Os {
                    call,
                    status: TIMED_OUT,
                });
            }
            let mut abstime = timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            let ns = i64::try_from(left.as_nanos()).unwrap_or(i64::MAX);
            // SAFETY: locked by us; the callbacks signal.
            unsafe {
                (self.conn.lib.pw_thread_loop_get_time)(self.conn.tloop, &mut abstime, ns);
                (self.conn.lib.pw_thread_loop_timed_wait_full)(self.conn.tloop, &mut abstime);
            }
        }
    }

    /// Waits until the daemon has answered everything asked before.
    pub fn round_trip(&self, deadline: Instant) -> Result<(), BackendError> {
        // SAFETY: the core is live and the loop locked.
        let seq = unsafe { core_sync(self.conn.core(), PW_ID_CORE, 0) };
        if seq < 0 {
            return Err(BackendError::Os {
                call: "pw_core_sync",
                status: seq,
            });
        }
        self.wait_for(deadline, "pipewire round trip", |l| {
            Ok(l.with_state(|s| s.done == Some(seq)))
        })
    }

    /// The core, its name, then the registry and the metadatas' properties.
    fn greet(&self, deadline: Instant) -> Result<(), BackendError> {
        let conn = self.conn;
        let shared = conn.shared();
        let data = conn.shared.as_ptr().cast::<c_void>();
        let private = private_remote();
        let remote: Vec<(&str, &str)> = private
            .and_then(|r| r.to_str().ok())
            .map(|r| ("remote.name", r))
            .into_iter()
            .collect();
        // SAFETY: the loop is locked; what is handed out lives in `Shared`
        // until the connection's `Drop`.
        unsafe {
            let props = properties(conn.lib, &remote);
            let core = (conn.lib.pw_context_connect)(conn.context, props, 0);
            if core.is_null() {
                return Err(BackendError::Unavailable(NOT_RUNNING.to_owned()));
            }
            conn.core.set(core);
            core_add_listener(core, shared.core_hook.get(), &CORE_EVENTS, data);
        }
        self.round_trip(deadline)?;
        let name = self.with_state(|s| s.core_name.clone());
        if private.is_some() && name.as_deref() != Some(PRIVATE_CORE) {
            return Err(BackendError::Unavailable(format!(
                "not the private test daemon: {name:?}"
            )));
        }
        // SAFETY: as above.
        unsafe {
            let registry = core_get_registry(conn.core());
            if registry.is_null() {
                return Err(BackendError::Os {
                    call: "pw_core_get_registry",
                    status: -1,
                });
            }
            shared.registry.adopt(conn.lib, registry.cast());
            let hook = shared.registry.events.get();
            registry_add_listener(registry, hook, &REGISTRY_EVENTS, data);
        }
        // The globals, then what the metadatas bound among them hold.
        self.round_trip(deadline)?;
        self.round_trip(deadline)
    }

    /// Links our port to theirs, or theirs to ours, for as long as we are
    /// connected.
    pub fn link(&self, output_port: u32, input_port: u32) -> Result<(), BackendError> {
        let conn = self.conn;
        let (out, input) = (output_port.to_string(), input_port.to_string());
        let items = [("link.output.port", &*out), ("link.input.port", &*input)];
        let proxy: *mut pw_proxy = with_dict(&items, |dict| {
            // SAFETY: the loop is locked and the core live; the dict lives
            // through the call.
            unsafe {
                core_create_object(
                    conn.core(),
                    c"link-factory",
                    PW_TYPE_INTERFACE_Link,
                    PW_VERSION_LINK,
                    dict,
                )
            }
        });
        if proxy.is_null() {
            return Err(BackendError::Os {
                call: "pipewire link",
                status: -1,
            });
        }
        let link = NonNull::from(Box::leak(Box::new(LinkProxy {
            lib: conn.lib,
            tloop: conn.tloop,
            proxy: Proxy::new(),
            state: Cell::new(0),
        })));
        // SAFETY: the link stays in place until the connection's `Drop`.
        unsafe {
            let l = link.as_ref();
            l.proxy.adopt(conn.lib, proxy);
            let data = link.as_ptr().cast::<c_void>();
            link_add_listener(proxy.cast(), l.proxy.events.get(), &LINK_EVENTS, data);
        }
        conn.links.borrow_mut().push(link);
        Ok(())
    }

    /// Whether every link we made is active; an error when one failed.
    pub fn links_are_active(&self) -> Result<bool, BackendError> {
        let links = self.conn.links.borrow();
        let mut all = true;
        for link in links.iter() {
            // SAFETY: freed only in the connection's `Drop`.
            let state = unsafe { link.as_ref() }.state.get();
            if state == PW_LINK_STATE_ERROR {
                return Err(BackendError::Os {
                    call: "pipewire link",
                    status: -libc::EINVAL,
                });
            }
            all &= state == PW_LINK_STATE_ACTIVE;
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_real_time_configuration_is_asked_for_below_1_3_81() {
        assert!(needs_rt_config((0, 3, 65)));
        assert!(needs_rt_config((1, 2, 7)));
        assert!(needs_rt_config((1, 3, 80)));
        assert!(!needs_rt_config((1, 3, 81)));
        assert!(!needs_rt_config((1, 6, 2)));
    }

    #[test]
    fn no_library_is_said_in_words() {
        let deadline = Instant::now() + Duration::from_secs(1);
        let err = Connection::connect_to(Err(super::super::ffi::NO_LIBRARY), deadline);
        assert_eq!(
            err.err(),
            Some(BackendError::Unavailable(
                super::super::ffi::NO_LIBRARY.to_owned()
            ))
        );
    }

    #[test]
    fn what_the_settings_force_is_read() {
        let mut f = Forced::default();
        f.apply(Some("clock.force-rate"), Some("48000"));
        f.apply(Some("clock.force-quantum"), Some(" 1024 "));
        f.apply(Some("clock.min-quantum"), Some("32"));
        let both = Forced {
            rate: Some(48_000),
            block: Some(1024),
        };
        assert_eq!(f, both);
        f.apply(Some("clock.force-rate"), Some("0"));
        assert_eq!(f.rate, None, "0 forces nothing");
        f.apply(Some("clock.force-quantum"), None);
        assert_eq!(f.block, None, "gone");
        f = both;
        f.apply(Some("clock.force-rate"), Some("fast"));
        assert_eq!(f.rate, None, "not a number");
        f = both;
        f.apply(None, None);
        assert_eq!(f, Forced::default(), "every property gone");
    }

    #[test]
    fn a_broken_connection_is_a_daemon_that_is_gone() {
        assert_eq!(
            error_of(PW_ID_CORE, -libc::EPIPE),
            BackendError::Unavailable(NOT_RUNNING.to_owned())
        );
        for (id, res) in [
            (7, -libc::EINVAL),
            (7, -libc::EPIPE),
            (PW_ID_CORE, -libc::EPROTO),
        ] {
            let os = BackendError::Os {
                call: "pipewire",
                status: res,
            };
            assert_eq!(error_of(id, res), os, "{id} {res}");
        }
    }
}
