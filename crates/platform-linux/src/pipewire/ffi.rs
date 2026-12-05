//! What VizDAW uses of `libpipewire-0.3.so.0`, opened at run time.
//!
//! The declarations follow the headers of PipeWire 0.3.65, the oldest
//! version we run with: `pipewire/{pipewire,core,context,filter,link,
//! properties,proxy,stream,thread-loop}.h`, `pipewire/extensions/metadata.h`
//! and `spa/{utils,buffer,node,param,pod}/*.h`. Those headers are
//!
//! Copyright © 2018-2021 Wim Taymans
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the "Software"),
//! to deal in the Software without restriction, including without limitation
//! the rights to use, copy, modify, merge, publish, distribute, sublicense,
//! and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice (including the next
//! paragraph) shall be included in all copies or substantial portions of the
//! Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.  IN NO EVENT SHALL
//! THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
//! FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
//! DEALINGS IN THE SOFTWARE.
//!
//! (the MIT licence, also in `scripts/licence-texts/pipewire/COPYING`).
//!
//! **A version number of an event table is never raised above 0.3.65's**
//! without the members that come with it: the library reads the table as far
//! as the number promises.
#![allow(non_camel_case_types, non_upper_case_globals, missing_docs, dead_code)]

use crate::cabi::{self, constants, enums, functions, layouts, tables, texts};
use libc::{c_char, c_int, c_uint, c_void, timespec};
use std::ffi::CStr;
use std::sync::OnceLock;

/// The oldest PipeWire we run with.
pub const MIN_VERSION: (u32, u32, u32) = (0, 3, 65);
/// No libpipewire on this system.
pub const NO_LIBRARY: &str =
    "PipeWire is not installed. VizDAW's live audio on Linux needs PipeWire 0.3.65 or later.";
/// Older than `MIN_VERSION`, or without a function that version has.
pub const TOO_OLD: &str =
    "This PipeWire is too old. VizDAW's live audio on Linux needs PipeWire 0.3.65 or later.";

const SONAME: &str = "libpipewire-0.3.so.0";

/// A type that only the library looks into.
macro_rules! opaque {
    ($($name:ident)*) => {$(
        #[repr(C)]
        pub struct $name {
            _opaque: [u8; 0],
        }
    )*};
}

opaque! {
    pw_context pw_core pw_filter pw_link pw_loop pw_metadata pw_properties pw_proxy pw_registry
    pw_thread_loop spa_command
}

functions! {
    /// The library's exported functions. What its headers do inline is below,
    /// through the objects' method tables (`core_sync` and the others).
    pub struct Lib;

    fn pw_get_library_version() -> *const c_char;
    fn pw_init(argc: *mut c_int, argv: *mut *mut *mut c_char);

    fn pw_properties_new_dict(dict: *const spa_dict) -> *mut pw_properties;

    fn pw_thread_loop_new(name: *const c_char, props: *const spa_dict) -> *mut pw_thread_loop;
    fn pw_thread_loop_destroy(thread_loop: *mut pw_thread_loop);
    fn pw_thread_loop_get_loop(thread_loop: *mut pw_thread_loop) -> *mut pw_loop;
    fn pw_thread_loop_start(thread_loop: *mut pw_thread_loop) -> c_int;
    fn pw_thread_loop_stop(thread_loop: *mut pw_thread_loop);
    fn pw_thread_loop_lock(thread_loop: *mut pw_thread_loop);
    fn pw_thread_loop_unlock(thread_loop: *mut pw_thread_loop);
    fn pw_thread_loop_get_time(
        thread_loop: *mut pw_thread_loop, abstime: *mut timespec, timeout_ns: i64,
    ) -> c_int;
    fn pw_thread_loop_timed_wait_full(
        thread_loop: *mut pw_thread_loop, abstime: *mut timespec,
    ) -> c_int;
    fn pw_thread_loop_signal(thread_loop: *mut pw_thread_loop, wait_for_accept: bool);

    fn pw_context_new(
        main_loop: *mut pw_loop, props: *mut pw_properties, user_data_size: usize,
    ) -> *mut pw_context;
    fn pw_context_destroy(context: *mut pw_context);
    fn pw_context_connect(
        context: *mut pw_context, props: *mut pw_properties, user_data_size: usize,
    ) -> *mut pw_core;
    fn pw_core_disconnect(core: *mut pw_core) -> c_int;

    fn pw_proxy_add_listener(
        proxy: *mut pw_proxy, listener: *mut spa_hook, events: *const pw_proxy_events,
        data: *mut c_void,
    );
    fn pw_proxy_destroy(proxy: *mut pw_proxy);
    fn pw_proxy_get_id(proxy: *mut pw_proxy) -> u32;

    fn pw_filter_new(
        core: *mut pw_core, name: *const c_char, props: *mut pw_properties,
    ) -> *mut pw_filter;
    fn pw_filter_destroy(filter: *mut pw_filter);
    fn pw_filter_add_listener(
        filter: *mut pw_filter, listener: *mut spa_hook, events: *const pw_filter_events,
        data: *mut c_void,
    );
    fn pw_filter_connect(
        filter: *mut pw_filter, flags: pw_filter_flags, params: *mut *const spa_pod, n_params: u32,
    ) -> c_int;
    fn pw_filter_disconnect(filter: *mut pw_filter) -> c_int;
    fn pw_filter_get_node_id(filter: *mut pw_filter) -> u32;
    fn pw_filter_add_port(
        filter: *mut pw_filter, direction: pw_direction, flags: pw_filter_port_flags,
        port_data_size: usize, props: *mut pw_properties, params: *mut *const spa_pod,
        n_params: u32,
    ) -> *mut c_void;
    fn pw_filter_dequeue_buffer(port_data: *mut c_void) -> *mut pw_buffer;
    fn pw_filter_queue_buffer(port_data: *mut c_void, buffer: *mut pw_buffer) -> c_int;
}

enums! {
    pw_direction: c_uint;
    pw_filter_state: c_int;
    pw_filter_flags: c_uint;
    pw_filter_port_flags: c_uint;
    pw_link_state: c_int;
}

layouts! {
    #[repr(C)]
    Same struct spa_list { next: *mut spa_list, prev: *mut spa_list }

    #[repr(C)]
    Same struct spa_callbacks { funcs: *const c_void, data: *mut c_void }

    /// Zeroed before it is handed to an `add_listener`. It stays where it is
    /// until `hook_remove` or the end of the object it listens to.
    #[repr(C)]
    Same struct spa_hook {
        link: spa_list,
        cb: spa_callbacks,
        removed: Option<unsafe extern "C" fn(*mut spa_hook)>,
        r#priv: *mut c_void,
    }

    /// The beginning of every object with methods.
    #[repr(C)]
    Same struct spa_interface { r#type: *const c_char, version: u32, cb: spa_callbacks }

    #[repr(C)]
    Same struct spa_dict_item { key: *const c_char, value: *const c_char }

    #[repr(C)]
    Same struct spa_dict { flags: u32, n_items: u32, items: *const spa_dict_item }

    #[repr(C)]
    Same struct spa_fraction { num: u32, denom: u32 }

    /// A pod's header; `size` bytes of body follow.
    #[repr(C)]
    Same struct spa_pod { size: u32, r#type: u32 }

    /// `nsec` is `CLOCK_MONOTONIC`. Read only through a pointer: the
    /// library's is longer.
    #[repr(C)]
    AtMost struct spa_io_clock {
        flags: u32,
        id: u32,
        name: [c_char; 64],
        nsec: u64,
        rate: spa_fraction,
        position: u64,
        duration: u64,
        delay: i64,
        rate_diff: f64,
        next_nsec: u64,
    }

    /// Read only through a pointer: the library's is longer.
    #[repr(C)]
    AtMost struct spa_io_position { clock: spa_io_clock }

    #[repr(C)]
    Same struct spa_chunk { offset: u32, size: u32, stride: i32, flags: i32 }

    #[repr(C)]
    Same struct spa_data {
        r#type: u32,
        flags: u32,
        fd: i64,
        mapoffset: u32,
        maxsize: u32,
        data: *mut c_void,
        chunk: *mut spa_chunk,
    }

    #[repr(C)]
    Same struct spa_buffer {
        n_metas: u32,
        n_datas: u32,
        metas: *mut c_void,
        datas: *mut spa_data,
    }

    /// The library's, read through a pointer.
    #[repr(C)]
    AtMost struct pw_buffer { buffer: *mut spa_buffer }

    /// The library's, read through a pointer.
    #[repr(C)]
    AtMost struct pw_core_info {
        id: u32,
        cookie: u32,
        user_name: *const c_char,
        host_name: *const c_char,
        version: *const c_char,
        name: *const c_char,
    }

    /// The library's, read through a pointer.
    #[repr(C)]
    AtMost struct pw_link_info {
        id: u32,
        output_node_id: u32,
        output_port_id: u32,
        input_node_id: u32,
        input_port_id: u32,
        change_mask: u64,
        state: pw_link_state,
        error: *const c_char,
    }
}

tables! {
    events pw_core_events, PW_VERSION_CORE_EVENTS = 0 {
        fn info(data: *mut c_void, info: *const pw_core_info);
        fn done(data: *mut c_void, id: u32, seq: c_int);
        fn ping(data: *mut c_void, id: u32, seq: c_int);
        fn error(data: *mut c_void, id: u32, seq: c_int, res: c_int, message: *const c_char);
        fn remove_id(data: *mut c_void, id: u32);
        fn bound_id(data: *mut c_void, id: u32, global_id: u32);
        fn add_mem(data: *mut c_void, id: u32, kind: u32, fd: c_int, flags: u32);
        fn remove_mem(data: *mut c_void, id: u32);
    }

    methods pw_core_methods, PW_VERSION_CORE_METHODS = 0 {
        fn add_listener(
            object: *mut c_void, listener: *mut spa_hook, events: *const pw_core_events,
            data: *mut c_void,
        ) -> c_int;
        fn hello(object: *mut c_void, version: u32) -> c_int;
        fn sync(object: *mut c_void, id: u32, seq: c_int) -> c_int;
        fn pong(object: *mut c_void, id: u32, seq: c_int) -> c_int;
        fn error(
            object: *mut c_void, id: u32, seq: c_int, res: c_int, message: *const c_char,
        ) -> c_int;
        fn get_registry(
            object: *mut c_void, version: u32, user_data_size: usize,
        ) -> *mut pw_registry;
        fn create_object(
            object: *mut c_void, factory_name: *const c_char, kind: *const c_char, version: u32,
            props: *const spa_dict, user_data_size: usize,
        ) -> *mut c_void;
    }

    events pw_registry_events, PW_VERSION_REGISTRY_EVENTS = 0 {
        fn global(
            data: *mut c_void, id: u32, permissions: u32, kind: *const c_char, version: u32,
            props: *const spa_dict,
        );
        fn global_remove(data: *mut c_void, id: u32);
    }

    methods pw_registry_methods, PW_VERSION_REGISTRY_METHODS = 0 {
        fn add_listener(
            object: *mut c_void, listener: *mut spa_hook, events: *const pw_registry_events,
            data: *mut c_void,
        ) -> c_int;
        fn bind(
            object: *mut c_void, id: u32, kind: *const c_char, version: u32, user_data_size: usize,
        ) -> *mut c_void;
    }

    events pw_metadata_events, PW_VERSION_METADATA_EVENTS = 0 {
        fn property(
            data: *mut c_void, subject: u32, key: *const c_char, kind: *const c_char,
            value: *const c_char,
        ) -> c_int;
    }

    methods pw_metadata_methods, PW_VERSION_METADATA_METHODS = 0 {
        fn add_listener(
            object: *mut c_void, listener: *mut spa_hook, events: *const pw_metadata_events,
            data: *mut c_void,
        ) -> c_int;
    }

    events pw_link_events, PW_VERSION_LINK_EVENTS = 0 {
        fn info(data: *mut c_void, info: *const pw_link_info);
    }

    methods pw_link_methods, PW_VERSION_LINK_METHODS = 0 {
        fn add_listener(
            object: *mut c_void, listener: *mut spa_hook, events: *const pw_link_events,
            data: *mut c_void,
        ) -> c_int;
    }

    events pw_proxy_events, PW_VERSION_PROXY_EVENTS = 0 {
        fn destroy(data: *mut c_void);
        fn bound(data: *mut c_void, global_id: u32);
        fn removed(data: *mut c_void);
        fn done(data: *mut c_void, seq: c_int);
        fn error(data: *mut c_void, seq: c_int, res: c_int, message: *const c_char);
    }

    events pw_filter_events, PW_VERSION_FILTER_EVENTS = 1 {
        fn destroy(data: *mut c_void);
        fn state_changed(
            data: *mut c_void, old: pw_filter_state, state: pw_filter_state, error: *const c_char,
        );
        fn io_changed(
            data: *mut c_void, port_data: *mut c_void, id: u32, area: *mut c_void, size: u32,
        );
        fn param_changed(
            data: *mut c_void, port_data: *mut c_void, id: u32, param: *const spa_pod,
        );
        fn add_buffer(data: *mut c_void, port_data: *mut c_void, buffer: *mut pw_buffer);
        fn remove_buffer(data: *mut c_void, port_data: *mut c_void, buffer: *mut pw_buffer);
        fn process(data: *mut c_void, position: *mut spa_io_position);
        fn drained(data: *mut c_void);
        fn command(data: *mut c_void, command: *const spa_command);
    }
}

constants! {
    Same PW_ID_CORE: u32 = 0;
    Same SPA_ID_INVALID: u32 = u32::MAX;

    AtMost PW_VERSION_REGISTRY: u32 = 3;
    AtMost PW_VERSION_METADATA: u32 = 3;
    AtMost PW_VERSION_LINK: u32 = 3;

    Same PW_DIRECTION_INPUT: pw_direction = 0;
    Same PW_DIRECTION_OUTPUT: pw_direction = 1;

    Same PW_FILTER_STATE_ERROR: pw_filter_state = -1;
    Same PW_FILTER_STATE_UNCONNECTED: pw_filter_state = 0;
    Same PW_FILTER_STATE_CONNECTING: pw_filter_state = 1;
    Same PW_FILTER_STATE_PAUSED: pw_filter_state = 2;
    Same PW_FILTER_STATE_STREAMING: pw_filter_state = 3;

    Same PW_FILTER_FLAG_RT_PROCESS: pw_filter_flags = 4;
    Same PW_FILTER_FLAG_CUSTOM_LATENCY: pw_filter_flags = 8;
    Same PW_FILTER_PORT_FLAG_MAP_BUFFERS: pw_filter_port_flags = 1;

    Same PW_LINK_STATE_ERROR: pw_link_state = -2;
    Same PW_LINK_STATE_UNLINKED: pw_link_state = -1;
    Same PW_LINK_STATE_PAUSED: pw_link_state = 3;
    Same PW_LINK_STATE_ACTIVE: pw_link_state = 4;

    Same SPA_PARAM_Latency: u32 = 15;
    Same SPA_TYPE_OBJECT_ParamLatency: u32 = 0x4000B;
    Same SPA_PARAM_LATENCY_direction: u32 = 1;
    Same SPA_PARAM_LATENCY_minQuantum: u32 = 2;
    Same SPA_PARAM_LATENCY_maxQuantum: u32 = 3;
    Same SPA_PARAM_LATENCY_minRate: u32 = 4;
    Same SPA_PARAM_LATENCY_maxRate: u32 = 5;
    Same SPA_PARAM_LATENCY_minNs: u32 = 6;
    Same SPA_PARAM_LATENCY_maxNs: u32 = 7;

    Same SPA_TYPE_Id: u32 = 3;
    Same SPA_TYPE_Int: u32 = 4;
    Same SPA_TYPE_Long: u32 = 5;
    Same SPA_TYPE_Float: u32 = 6;
    Same SPA_TYPE_Object: u32 = 15;
}

texts! {
    PW_TYPE_INTERFACE_Node = c"PipeWire:Interface:Node";
    PW_TYPE_INTERFACE_Port = c"PipeWire:Interface:Port";
    PW_TYPE_INTERFACE_Link = c"PipeWire:Interface:Link";
    PW_TYPE_INTERFACE_Metadata = c"PipeWire:Interface:Metadata";
}

/// All of the above, for `tests/ffi_headers.rs`.
pub const INTERFACE: cabi::Interface = cabi::Interface {
    functions: FUNCTIONS,
    layouts: LAYOUTS,
    tables: TABLES,
    constants: CONSTANTS,
    enums: ENUMS,
    texts: TEXTS,
};

/// The library, opened once per process and never closed. The text says why
/// not.
pub fn lib() -> Result<&'static Lib, &'static str> {
    static LIB: OnceLock<Result<Lib, &'static str>> = OnceLock::new();
    let lib = LIB.get_or_init(|| {
        let lib = load(SONAME)?;
        // SAFETY: both arguments may be null; this is the only call.
        unsafe { (lib.pw_init)(std::ptr::null_mut(), std::ptr::null_mut()) };
        Ok(lib)
    });
    lib.as_ref().map_err(|e| *e)
}

/// The library of this file name, not yet initialised.
pub(crate) fn load(soname: &str) -> Result<Lib, &'static str> {
    // SAFETY: libpipewire has no initialiser that asks anything of us.
    let library = unsafe { libloading::Library::new(soname) }.map_err(|_| NO_LIBRARY)?;
    // SAFETY: `tests/ffi_headers.rs` compares each type with the headers.
    let lib = unsafe { Lib::symbols(library) }.ok_or(TOO_OLD)?;
    // SAFETY: works before `pw_init`, and returns a constant text.
    let version = unsafe { CStr::from_ptr((lib.pw_get_library_version)()) };
    if new_enough(&version.to_string_lossy()) {
        Ok(lib)
    } else {
        Err(TOO_OLD)
    }
}

fn new_enough(version: &str) -> bool {
    parse_version(version).is_some_and(|v| v >= MIN_VERSION)
}

/// The three numbers a version text begins with; what follows the third
/// ("~rc") is left out.
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.splitn(3, '.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let rest = parts.next()?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    Some((major, minor, rest.get(..end)?.parse().ok()?))
}

/// What a method that the library does not have returns, as in its headers.
const NOT_THERE: c_int = -libc::ENOTSUP;

/// Calls a method of `$object`, as the headers' `spa_interface_call_res`:
/// `$missing` when its table is older than `$since` or has no such entry.
macro_rules! method {
    ($missing:expr, $object:expr, $methods:ty, $method:ident, $since:literal $(, $arg:expr)*) => {{
        let cb = (*$object.cast::<spa_interface>()).cb;
        let table = cb.funcs.cast::<$methods>();
        // Only single fields are read: the library's table may be shorter
        // than ours where its version is older.
        let function = if !table.is_null() && is_since((*table).version, $since) {
            (*table).$method
        } else {
            None
        };
        match function {
            Some(f) => f(cb.data $(, $arg)*),
            None => $missing,
        }
    }};
}

/// Whether a table of `version` has the members added in `since`.
fn is_since(version: u32, since: u32) -> bool {
    version >= since
}

/// # Safety
/// `core` is live and its loop locked; `listener` is zeroed, and it, `events`
/// and what `data` points to stay valid and in place until `hook_remove`.
pub unsafe fn core_add_listener(
    core: *mut pw_core,
    listener: *mut spa_hook,
    events: *const pw_core_events,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the caller's; an object with methods begins with a
    // `spa_interface`.
    unsafe {
        method!(
            NOT_THERE,
            core,
            pw_core_methods,
            add_listener,
            0,
            listener,
            events,
            data
        )
    }
}

/// The `done` event has the returned number, unless it is an error (< 0).
///
/// # Safety
/// `core` is live and its loop locked.
pub unsafe fn core_sync(core: *mut pw_core, id: u32, seq: c_int) -> c_int {
    // SAFETY: as `core_add_listener`.
    unsafe { method!(NOT_THERE, core, pw_core_methods, sync, 0, id, seq) }
}

/// The registry, to destroy as a proxy; null when there is none.
///
/// # Safety
/// `core` is live and its loop locked.
pub unsafe fn core_get_registry(core: *mut pw_core) -> *mut pw_registry {
    // SAFETY: as `core_add_listener`.
    unsafe {
        method!(
            std::ptr::null_mut(),
            core,
            pw_core_methods,
            get_registry,
            0,
            PW_VERSION_REGISTRY,
            0
        )
    }
}

/// A new object of the daemon, as a proxy of interface `kind`; null when it
/// can't be asked for. A daemon that refuses says so in the `error` event.
///
/// # Safety
/// `core` is live and its loop locked; `props` is null or valid.
pub unsafe fn core_create_object(
    core: *mut pw_core,
    factory: &CStr,
    kind: &CStr,
    version: u32,
    props: *const spa_dict,
) -> *mut pw_proxy {
    // SAFETY: as `core_add_listener`.
    let object = unsafe {
        method!(
            std::ptr::null_mut(),
            core,
            pw_core_methods,
            create_object,
            0,
            factory.as_ptr(),
            kind.as_ptr(),
            version,
            props,
            0
        )
    };
    object.cast()
}

/// # Safety
/// As `core_add_listener`, for a live registry.
pub unsafe fn registry_add_listener(
    registry: *mut pw_registry,
    listener: *mut spa_hook,
    events: *const pw_registry_events,
    data: *mut c_void,
) -> c_int {
    // SAFETY: as `core_add_listener`.
    unsafe {
        method!(
            NOT_THERE,
            registry,
            pw_registry_methods,
            add_listener,
            0,
            listener,
            events,
            data
        )
    }
}

/// A proxy for the global `id`, which is of interface `kind`; null when it
/// can't be asked for.
///
/// # Safety
/// `registry` is live and its loop locked.
pub unsafe fn registry_bind(
    registry: *mut pw_registry,
    id: u32,
    kind: &CStr,
    version: u32,
) -> *mut pw_proxy {
    // SAFETY: as `core_add_listener`.
    let object = unsafe {
        method!(
            std::ptr::null_mut(),
            registry,
            pw_registry_methods,
            bind,
            0,
            id,
            kind.as_ptr(),
            version,
            0
        )
    };
    object.cast()
}

/// # Safety
/// As `core_add_listener`, for a live metadata object.
pub unsafe fn metadata_add_listener(
    metadata: *mut pw_metadata,
    listener: *mut spa_hook,
    events: *const pw_metadata_events,
    data: *mut c_void,
) -> c_int {
    // SAFETY: as `core_add_listener`.
    unsafe {
        method!(
            NOT_THERE,
            metadata,
            pw_metadata_methods,
            add_listener,
            0,
            listener,
            events,
            data
        )
    }
}

/// # Safety
/// As `core_add_listener`, for a live link.
pub unsafe fn link_add_listener(
    link: *mut pw_link,
    listener: *mut spa_hook,
    events: *const pw_link_events,
    data: *mut c_void,
) -> c_int {
    // SAFETY: as `core_add_listener`.
    unsafe {
        method!(
            NOT_THERE,
            link,
            pw_link_methods,
            add_listener,
            0,
            listener,
            events,
            data
        )
    }
}

/// Ends a listener. A hook that was never added (zeroed) or is removed
/// already is left alone.
///
/// # Safety
/// The loop is locked or stopped, and the object the hook listens to is
/// still live, or the hook is zeroed or was removed by this function.
pub unsafe fn hook_remove(hook: *mut spa_hook) {
    // SAFETY: a linked hook's neighbours are live; the library set `removed`.
    // Both are cleared first: a second call must not reach neighbours that
    // may be gone by then.
    unsafe {
        let link = std::ptr::replace(
            &raw mut (*hook).link,
            spa_list {
                next: std::ptr::null_mut(),
                prev: std::ptr::null_mut(),
            },
        );
        let removed = (*hook).removed.take();
        if !link.prev.is_null() {
            (*link.prev).next = link.next;
            (*link.next).prev = link.prev;
        }
        if let Some(removed) = removed {
            removed(hook);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::{null, null_mut};

    #[test]
    fn versions_parse() {
        assert_eq!(parse_version("1.6.2"), Some((1, 6, 2)));
        assert_eq!(parse_version("0.3.65"), Some((0, 3, 65)));
        assert_eq!(parse_version("1.4.0~rc"), Some((1, 4, 0)));
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("1.6"), None);
        assert_eq!(parse_version("1.6.x"), None);
    }

    #[test]
    fn older_than_the_minimum_is_too_old() {
        for (version, enough) in [
            ("0.3.64", false),
            ("0.2.99", false),
            ("", false),
            ("0.3.65", true),
            ("1.0.5", true),
        ] {
            assert_eq!(new_enough(version), enough, "{version}");
        }
    }

    #[test]
    fn a_missing_library_is_an_error() {
        assert_eq!(load("libvizdaw-no-such.so.0").err(), Some(NO_LIBRARY));
    }

    #[test]
    fn a_library_without_the_functions_is_an_error() {
        let libc = if cfg!(target_os = "macos") {
            "libSystem.B.dylib"
        } else {
            "libc.so.6"
        };
        assert_eq!(load(libc).err(), Some(TOO_OLD));
    }

    /// An object whose `sync` adds its arguments and what `data` points to.
    unsafe extern "C" fn sync(object: *mut c_void, id: u32, seq: c_int) -> c_int {
        // SAFETY: the tests pass an `i32`.
        unsafe { *object.cast::<c_int>() + id as c_int + seq }
    }

    fn object(funcs: *const pw_core_methods, data: &mut c_int) -> spa_interface {
        spa_interface {
            r#type: null(),
            version: 3,
            cb: spa_callbacks {
                funcs: funcs.cast(),
                data: (&raw mut *data).cast(),
            },
        }
    }

    #[test]
    fn a_method_is_called_with_the_objects_data() {
        let methods = pw_core_methods {
            sync: Some(sync),
            ..pw_core_methods::EMPTY
        };
        let mut data = 100;
        let mut core = object(&methods, &mut data);
        // SAFETY: `core` is an object with methods.
        assert_eq!(unsafe { core_sync((&raw mut core).cast(), 20, 3) }, 123);
    }

    #[test]
    fn a_method_that_is_not_there_is_an_error() {
        let (mut data, empty) = (0, pw_core_methods::EMPTY);
        for funcs in [null(), &raw const empty] {
            let mut core = object(funcs, &mut data);
            let core = (&raw mut core).cast();
            // SAFETY: `core` is an object with methods.
            unsafe {
                assert_eq!(core_sync(core, 0, 0), -libc::ENOTSUP);
                assert!(core_get_registry(core).is_null());
                assert!(core_create_object(core, c"f", c"t", 3, null()).is_null());
            }
        }
        assert!(is_since(1, 1) && is_since(0, 0) && !is_since(0, 1));
    }

    unsafe extern "C" fn mark_removed(hook: *mut spa_hook) {
        // SAFETY: the test's hook.
        unsafe { (*hook).removed = None };
    }

    #[test]
    fn a_removed_hook_leaves_its_list_whole() {
        let blank = spa_hook {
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
        };
        let (mut head, mut hook) = (blank, blank);
        // SAFETY: both stay in place; never added is nothing to remove.
        unsafe { hook_remove(&raw mut hook) };

        let list = &raw mut head.link;
        let own = &raw mut hook;
        // SAFETY: both stay in place and are reached by pointer only.
        unsafe {
            (*own).link = spa_list {
                next: list,
                prev: list,
            };
            (*own).removed = Some(mark_removed);
            *list = spa_list {
                next: own.cast(),
                prev: own.cast(),
            };
            hook_remove(own);
            assert_eq!(((*list).next, (*list).prev), (list, list));
            assert!((*own).removed.is_none(), "the library was told");
        }
    }

    unsafe extern "C" fn count_removed(hook: *mut spa_hook) {
        // SAFETY: the test's hook, whose `priv` points to the count.
        unsafe { *(*hook).r#priv.cast::<u32>() += 1 };
    }

    #[test]
    fn a_second_removal_touches_nothing() {
        let mut told = 0u32;
        let blank = spa_hook {
            link: spa_list {
                next: null_mut(),
                prev: null_mut(),
            },
            cb: spa_callbacks {
                funcs: null(),
                data: null_mut(),
            },
            removed: Some(count_removed),
            r#priv: (&raw mut told).cast(),
        };
        let (mut head, mut a, mut b) = (blank, blank, blank);
        let (list, a, b) = (&raw mut head.link, &raw mut a, &raw mut b);
        // SAFETY: all stay in place and are reached by pointer only; a hook
        // begins with its `link`.
        unsafe {
            // head <-> a <-> b <-> head
            (*list).next = a.cast();
            (*list).prev = b.cast();
            (*a).link.next = b.cast();
            (*a).link.prev = list;
            (*b).link.next = list;
            (*b).link.prev = a.cast();
            hook_remove(a);
            hook_remove(b);
            assert_eq!(*(*a).r#priv.cast::<u32>(), 2, "each was told once");
            // b's memory may be another's by now.
            let other = list.wrapping_add(1);
            (*b).link = spa_list {
                next: other,
                prev: other,
            };
            hook_remove(a);
            assert_eq!(((*b).link.next, (*b).link.prev), (other, other));
            assert_eq!(((*list).next, (*list).prev), (list, list));
            assert_eq!(*(*a).r#priv.cast::<u32>(), 2, "not told again");
        }
    }
}
