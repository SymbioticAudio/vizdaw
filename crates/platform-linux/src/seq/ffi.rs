//! What VizDAW uses of `libasound.so.2`, opened at run time: the sequencer
//! client interface of alsa-lib (LGPL-2.1-or-later), as its headers
//! `alsa/{seq,seq_event,seqmid,error}.h` declare it. The library is the
//! system's; nothing of it is linked or shipped.
#![allow(non_camel_case_types, missing_docs, dead_code)]

use crate::cabi::{self, constants, enums, functions, layouts};
use libc::{c_char, c_int, c_short, c_uint, c_void, pollfd};
use std::sync::OnceLock;

/// No libasound on this system.
pub const NO_LIBRARY: &str = "libasound.so.2 is not installed";
/// It lacks a function we call.
pub const TOO_OLD: &str = "libasound.so.2 is too old";

const SONAME: &str = "libasound.so.2";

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
    snd_seq_t snd_seq_client_info_t snd_seq_port_info_t snd_seq_query_subscribe_t
    snd_seq_queue_status_t
}

functions! {
    /// The library's functions. Those that return an `int` return a negative
    /// errno for an error, whose text is `snd_strerror`'s.
    pub struct Lib;

    fn snd_strerror(errnum: c_int) -> *const c_char;

    fn snd_seq_open(
        handle: *mut *mut snd_seq_t, name: *const c_char, streams: c_int, mode: c_int,
    ) -> c_int;
    fn snd_seq_close(handle: *mut snd_seq_t) -> c_int;
    fn snd_seq_client_id(handle: *mut snd_seq_t) -> c_int;
    fn snd_seq_set_client_name(seq: *mut snd_seq_t, name: *const c_char) -> c_int;
    fn snd_seq_set_client_pool_output(seq: *mut snd_seq_t, size: usize) -> c_int;
    fn snd_seq_set_client_pool_input(seq: *mut snd_seq_t, size: usize) -> c_int;
    fn snd_seq_poll_descriptors_count(handle: *mut snd_seq_t, events: c_short) -> c_int;
    fn snd_seq_poll_descriptors(
        handle: *mut snd_seq_t, pfds: *mut pollfd, space: c_uint, events: c_short,
    ) -> c_int;

    fn snd_seq_client_info_malloc(ptr: *mut *mut snd_seq_client_info_t) -> c_int;
    fn snd_seq_client_info_free(ptr: *mut snd_seq_client_info_t);
    fn snd_seq_client_info_set_client(info: *mut snd_seq_client_info_t, client: c_int);
    fn snd_seq_client_info_get_client(info: *const snd_seq_client_info_t) -> c_int;
    fn snd_seq_client_info_get_name(info: *mut snd_seq_client_info_t) -> *const c_char;
    fn snd_seq_query_next_client(handle: *mut snd_seq_t, info: *mut snd_seq_client_info_t) -> c_int;

    fn snd_seq_port_info_malloc(ptr: *mut *mut snd_seq_port_info_t) -> c_int;
    fn snd_seq_port_info_free(ptr: *mut snd_seq_port_info_t);
    fn snd_seq_port_info_set_client(info: *mut snd_seq_port_info_t, client: c_int);
    fn snd_seq_port_info_set_port(info: *mut snd_seq_port_info_t, port: c_int);
    fn snd_seq_port_info_set_name(info: *mut snd_seq_port_info_t, name: *const c_char);
    fn snd_seq_port_info_set_capability(info: *mut snd_seq_port_info_t, capability: c_uint);
    fn snd_seq_port_info_set_type(info: *mut snd_seq_port_info_t, kind: c_uint);
    fn snd_seq_port_info_set_midi_channels(info: *mut snd_seq_port_info_t, channels: c_int);
    fn snd_seq_port_info_set_timestamping(info: *mut snd_seq_port_info_t, enable: c_int);
    fn snd_seq_port_info_set_timestamp_real(info: *mut snd_seq_port_info_t, realtime: c_int);
    fn snd_seq_port_info_set_timestamp_queue(info: *mut snd_seq_port_info_t, queue: c_int);
    fn snd_seq_port_info_get_port(info: *const snd_seq_port_info_t) -> c_int;
    fn snd_seq_port_info_get_name(info: *const snd_seq_port_info_t) -> *const c_char;
    fn snd_seq_port_info_get_capability(info: *const snd_seq_port_info_t) -> c_uint;
    fn snd_seq_port_info_get_type(info: *const snd_seq_port_info_t) -> c_uint;
    fn snd_seq_query_next_port(handle: *mut snd_seq_t, info: *mut snd_seq_port_info_t) -> c_int;
    fn snd_seq_create_port(handle: *mut snd_seq_t, info: *mut snd_seq_port_info_t) -> c_int;

    fn snd_seq_connect_from(
        seq: *mut snd_seq_t, my_port: c_int, src_client: c_int, src_port: c_int,
    ) -> c_int;
    fn snd_seq_connect_to(
        seq: *mut snd_seq_t, my_port: c_int, dest_client: c_int, dest_port: c_int,
    ) -> c_int;
    fn snd_seq_disconnect_from(
        seq: *mut snd_seq_t, my_port: c_int, src_client: c_int, src_port: c_int,
    ) -> c_int;

    fn snd_seq_query_subscribe_malloc(ptr: *mut *mut snd_seq_query_subscribe_t) -> c_int;
    fn snd_seq_query_subscribe_free(ptr: *mut snd_seq_query_subscribe_t);
    fn snd_seq_query_subscribe_set_root(
        info: *mut snd_seq_query_subscribe_t, addr: *const snd_seq_addr_t,
    );
    fn snd_seq_query_subscribe_set_type(
        info: *mut snd_seq_query_subscribe_t, kind: snd_seq_query_subs_type_t,
    );
    fn snd_seq_query_subscribe_set_index(info: *mut snd_seq_query_subscribe_t, index: c_int);
    fn snd_seq_query_subscribe_get_addr(
        info: *const snd_seq_query_subscribe_t,
    ) -> *const snd_seq_addr_t;
    fn snd_seq_query_port_subscribers(
        seq: *mut snd_seq_t, subs: *mut snd_seq_query_subscribe_t,
    ) -> c_int;

    fn snd_seq_alloc_named_queue(seq: *mut snd_seq_t, name: *const c_char) -> c_int;
    fn snd_seq_free_queue(handle: *mut snd_seq_t, queue: c_int) -> c_int;
    fn snd_seq_control_queue(
        seq: *mut snd_seq_t, queue: c_int, kind: c_int, value: c_int, ev: *mut snd_seq_event_t,
    ) -> c_int;
    fn snd_seq_queue_status_malloc(ptr: *mut *mut snd_seq_queue_status_t) -> c_int;
    fn snd_seq_queue_status_free(ptr: *mut snd_seq_queue_status_t);
    fn snd_seq_queue_status_get_real_time(
        info: *const snd_seq_queue_status_t,
    ) -> *const snd_seq_real_time_t;
    fn snd_seq_get_queue_status(
        handle: *mut snd_seq_t, queue: c_int, status: *mut snd_seq_queue_status_t,
    ) -> c_int;

    fn snd_seq_event_output_direct(handle: *mut snd_seq_t, ev: *mut snd_seq_event_t) -> c_int;
    fn snd_seq_drain_output(handle: *mut snd_seq_t) -> c_int;
    fn snd_seq_drop_output(handle: *mut snd_seq_t) -> c_int;
    fn snd_seq_drop_input(handle: *mut snd_seq_t) -> c_int;
    fn snd_seq_set_input_buffer_size(handle: *mut snd_seq_t, size: usize) -> c_int;
    fn snd_seq_event_input(handle: *mut snd_seq_t, ev: *mut *mut snd_seq_event_t) -> c_int;
    fn snd_seq_event_input_pending(seq: *mut snd_seq_t, fetch_sequencer: c_int) -> c_int;
}

enums! {
    snd_seq_query_subs_type_t: c_uint;
}

layouts! {
    #[repr(C)]
    #[derive(Debug, PartialEq, Eq)]
    Same struct snd_seq_addr_t { client: u8, port: u8 }

    #[repr(C)]
    #[derive(Debug, PartialEq, Eq)]
    Same struct snd_seq_real_time_t { tv_sec: c_uint, tv_nsec: c_uint }

    #[repr(C)]
    Same union snd_seq_timestamp_t { tick: c_uint, time: snd_seq_real_time_t }

    #[repr(C)]
    Same struct snd_seq_ev_note_t {
        channel: u8,
        note: u8,
        velocity: u8,
        off_velocity: u8,
        duration: c_uint,
    }

    #[repr(C)]
    Same struct snd_seq_ev_ctrl_t {
        channel: u8,
        unused: [u8; 3],
        param: c_uint,
        value: c_int,
    }

    /// The bytes of a variable event (SysEx).
    #[repr(C, packed)]
    Same struct snd_seq_ev_ext_t { len: c_uint, ptr: *mut c_void }

    /// The event data we use.
    #[repr(C)]
    Same union snd_seq_event_data_t {
        note: snd_seq_ev_note_t,
        control: snd_seq_ev_ctrl_t,
        ext: snd_seq_ev_ext_t,
    }

    #[repr(C)]
    Same struct snd_seq_event_t {
        r#type: u8,
        flags: u8,
        tag: u8,
        queue: u8,
        time: snd_seq_timestamp_t,
        source: snd_seq_addr_t,
        dest: snd_seq_addr_t,
        data: snd_seq_event_data_t,
    }
}

constants! {
    Same SND_SEQ_OPEN_DUPLEX: c_int = 3;
    Same SND_SEQ_NONBLOCK: c_int = 1;

    Same SND_SEQ_CLIENT_SYSTEM: u8 = 0;
    Same SND_SEQ_ADDRESS_UNKNOWN: u8 = 253;
    Same SND_SEQ_ADDRESS_SUBSCRIBERS: u8 = 254;
    Same SND_SEQ_QUEUE_DIRECT: u8 = 253;

    Same SND_SEQ_TIME_STAMP_REAL: u8 = 1;
    Same SND_SEQ_TIME_MODE_ABS: u8 = 0;
    Same SND_SEQ_EVENT_LENGTH_FIXED: u8 = 0;
    Same SND_SEQ_EVENT_LENGTH_VARIABLE: u8 = 4;
    Same SND_SEQ_EVENT_LENGTH_MASK: u8 = 12;

    Same SND_SEQ_EVENT_NOTE: u8 = 5;
    Same SND_SEQ_EVENT_NOTEON: u8 = 6;
    Same SND_SEQ_EVENT_NOTEOFF: u8 = 7;
    Same SND_SEQ_EVENT_KEYPRESS: u8 = 8;
    Same SND_SEQ_EVENT_CONTROLLER: u8 = 10;
    Same SND_SEQ_EVENT_PGMCHANGE: u8 = 11;
    Same SND_SEQ_EVENT_CHANPRESS: u8 = 12;
    Same SND_SEQ_EVENT_PITCHBEND: u8 = 13;
    Same SND_SEQ_EVENT_CONTROL14: u8 = 14;
    Same SND_SEQ_EVENT_NONREGPARAM: u8 = 15;
    Same SND_SEQ_EVENT_REGPARAM: u8 = 16;
    Same SND_SEQ_EVENT_SONGPOS: u8 = 20;
    Same SND_SEQ_EVENT_SONGSEL: u8 = 21;
    Same SND_SEQ_EVENT_QFRAME: u8 = 22;
    Same SND_SEQ_EVENT_START: u8 = 30;
    Same SND_SEQ_EVENT_CONTINUE: u8 = 31;
    Same SND_SEQ_EVENT_STOP: u8 = 32;
    Same SND_SEQ_EVENT_CLOCK: u8 = 36;
    Same SND_SEQ_EVENT_TUNE_REQUEST: u8 = 40;
    Same SND_SEQ_EVENT_RESET: u8 = 41;
    Same SND_SEQ_EVENT_SENSING: u8 = 42;
    Same SND_SEQ_EVENT_SYSEX: u8 = 130;

    Same SND_SEQ_PORT_CAP_READ: c_uint = 1;
    Same SND_SEQ_PORT_CAP_WRITE: c_uint = 1 << 1;
    Same SND_SEQ_PORT_CAP_SUBS_READ: c_uint = 1 << 5;
    Same SND_SEQ_PORT_CAP_SUBS_WRITE: c_uint = 1 << 6;
    Same SND_SEQ_PORT_CAP_NO_EXPORT: c_uint = 1 << 7;
    Same SND_SEQ_PORT_TYPE_MIDI_GENERIC: c_uint = 1 << 1;
    Same SND_SEQ_PORT_TYPE_HARDWARE: c_uint = 1 << 16;
    Same SND_SEQ_PORT_TYPE_SOFTWARE: c_uint = 1 << 17;
    Same SND_SEQ_PORT_TYPE_APPLICATION: c_uint = 1 << 20;

    Same SND_SEQ_QUERY_SUBS_READ: snd_seq_query_subs_type_t = 0;
    Same SND_SEQ_QUERY_SUBS_WRITE: snd_seq_query_subs_type_t = 1;
}

/// All of the above, for `tests/ffi_headers.rs`.
pub const INTERFACE: cabi::Interface = cabi::Interface {
    functions: FUNCTIONS,
    layouts: LAYOUTS,
    tables: &[],
    constants: CONSTANTS,
    enums: ENUMS,
    texts: &[],
};

/// The library, opened once per process and never closed. The text says why
/// not.
pub fn lib() -> Result<&'static Lib, &'static str> {
    static LIB: OnceLock<Result<Lib, &'static str>> = OnceLock::new();
    LIB.get_or_init(|| load(SONAME)).as_ref().map_err(|e| *e)
}

/// The library of this file name.
pub(crate) fn load(soname: &str) -> Result<Lib, &'static str> {
    // SAFETY: libasound has no initialiser that asks anything of us.
    let library = unsafe { libloading::Library::new(soname) }.map_err(|_| NO_LIBRARY)?;
    // SAFETY: `tests/ffi_headers.rs` compares each type with the headers.
    unsafe { Lib::symbols(library) }.ok_or(TOO_OLD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_library_is_an_error() {
        assert_eq!(load("libvizdaw-no-such.so.2").err(), Some(NO_LIBRARY));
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
}
