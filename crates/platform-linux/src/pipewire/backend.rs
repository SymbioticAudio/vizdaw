//! `PipeWireBackend`: VizDAW's node in the graph. It is one `pw_filter` with
//! two mono outputs and one mono input per channel of the input device; we
//! pick the devices and make the links ourselves, and the graph's cycle runs
//! the renderer on PipeWire's real-time thread.

use super::client::{
    Alarms, Connection, Forced, Locked, TIMED_OUT, blank_hook, error_of, properties,
};
use super::ffi::{
    Lib, PW_DIRECTION_INPUT, PW_DIRECTION_OUTPUT, PW_FILTER_FLAG_CUSTOM_LATENCY,
    PW_FILTER_FLAG_RT_PROCESS, PW_FILTER_PORT_FLAG_MAP_BUFFERS, PW_FILTER_STATE_ERROR,
    PW_FILTER_STATE_PAUSED, PW_FILTER_STATE_STREAMING, PW_FILTER_STATE_UNCONNECTED, SPA_ID_INVALID,
    SPA_PARAM_Latency, pw_buffer, pw_direction, pw_filter, pw_filter_events, pw_filter_state,
    pw_thread_loop, spa_data, spa_hook, spa_io_clock, spa_io_position, spa_pod,
};
use super::graph::{DeviceNode, GraphModel, find};
use super::pod::read_latency;
use crate::cycle::{
    Clock, Latencies, Port, Render, RtContext, Slot, Watch, device_part, run, silence,
};
use core_engine::backend::{
    AudioBackend, AudioConfig, BackendEvent, MAX_INPUT_CHANNELS, StreamInfo,
};
use core_engine::error::BackendError;
use core_engine::pool::RtWorkgroup;
use core_engine::render::Renderer;
use libc::{c_char, c_void};
use std::cell::UnsafeCell;
use std::mem::ManuallyDrop;
use std::ptr::{NonNull, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The whole of `open`.
const OPEN_LIMIT: Duration = Duration::from_secs(2);
/// How long `open` waits for the rate and the buffer asked for, once linked.
const SETTLE_LIMIT: Duration = Duration::from_secs(1);
/// How long `stop` waits for a cycle to give the renderer back.
const STOP_LIMIT: Duration = Duration::from_secs(1);
/// Cycles in a row that `open` wants to see before it believes them.
const OPEN_CYCLES: u16 = 3;
/// Cycles in a row at another rate or block before it is reported.
const CHANGE_CYCLES: u16 = 4;
/// The rate a buffer size is asked at when no rate is.
const DEFAULT_RATE: u32 = 48_000;
/// What every port of ours carries.
const AUDIO_PORT: &str = "32 bit float mono audio";

/// The filter's properties for `cfg`, as the daemon reads them.
pub fn filter_props(cfg: &AudioConfig) -> Vec<(&'static str, String)> {
    let mut props: Vec<(&'static str, String)> = [
        ("node.name", "VizDAW"),
        ("node.description", "VizDAW"),
        ("media.type", "Audio"),
        ("media.category", "Duplex"),
        ("media.role", "Production"),
        ("node.autoconnect", "false"),
        ("node.always-process", "true"),
        ("node.pause-on-idle", "false"),
    ]
    .into_iter()
    .map(|(k, v)| (k, v.to_owned()))
    .collect();
    let rate = asked_rate(cfg);
    if let Some(n) = cfg.buffer_frames {
        let at = rate.unwrap_or(DEFAULT_RATE);
        props.push(("node.latency", format!("{n}/{at}")));
        props.push(("node.force-quantum", n.to_string()));
        props.push(("node.lock-quantum", "true".to_owned()));
    }
    if let Some(r) = rate {
        props.push(("node.rate", format!("1/{r}")));
        props.push(("node.force-rate", r.to_string()));
    }
    props
}

/// The rate asked for, in whole frames per second.
fn asked_rate(cfg: &AudioConfig) -> Option<u32> {
    let rate = cfg.sample_rate?.round();
    (rate >= 1.0).then_some(rate as u32)
}

/// The output and the input to open: the default output or the one
/// `cfg.device` names (by `node.name` or a unique description); with input,
/// the one `cfg.input_device` names, never another, else the output's own or
/// the default input ([`GraphModel::input_for`]).
pub fn pick(
    graph: &GraphModel,
    cfg: &AudioConfig,
) -> Result<(DeviceNode, Option<DeviceNode>), BackendError> {
    let out = match cfg.device.as_deref() {
        None => graph.default_output(),
        Some(key) => find(&graph.outputs(), key).cloned(),
    };
    let out = out
        .filter(|o| !o.inputs.is_empty())
        .ok_or(BackendError::NoDevice)?;
    if !cfg.input_enabled {
        return Ok((out, None));
    }
    // The output named as the input is its own input, as on the Mac.
    let key = cfg.input_device.as_deref();
    let key = key.filter(|k| *k != out.uid && *k != out.name);
    let input = graph.input_for(Some(&out), key);
    if key.is_some() && input.is_none() {
        return Err(BackendError::NoDevice);
    }
    Ok((out, input))
}

/// What the graph runs at, from what the cycles say: what was asked for, or
/// what the system forces instead, once they say so; else, after
/// `SETTLE_LIMIT`, whatever they say. `None`: wait on.
pub fn settle(
    settled: Option<(u32, u32)>,
    asked: (Option<u32>, Option<u32>),
    forced: Forced,
    waited: Duration,
) -> Option<(u32, u32)> {
    let (rate, block) = settled?;
    let rate_ok = asked.0.is_none_or(|r| r == rate) || forced.rate == Some(rate);
    let block_ok = asked.1.is_none_or(|b| b == block) || forced.block == Some(block);
    ((rate_ok && block_ok) || waited >= SETTLE_LIMIT).then_some((rate, block))
}

/// The events for a graph that has run at `settled` for a while, against
/// what `info` says; `info` then says it, so each is reported once.
pub fn changes(info: &mut StreamInfo, settled: Option<(u32, u32)>) -> Vec<BackendEvent> {
    let mut events = Vec::new();
    let Some((rate, block)) = settled else {
        return events;
    };
    if f64::from(rate) != info.sample_rate {
        info.sample_rate = f64::from(rate);
        events.push(BackendEvent::SampleRateChanged(f64::from(rate)));
    }
    if block != info.buffer_frames {
        info.buffer_frames = block;
        events.push(BackendEvent::BufferSizeChanged(block));
    }
    events
}

/// A cycle's time from the graph's clock. // RT
pub fn clock_of(c: &spa_io_clock) -> Clock {
    Clock {
        id: c.id,
        nsec: c.nsec,
        rate: c.rate.denom,
        position: c.position,
        duration: u32::try_from(c.duration).unwrap_or(u32::MAX),
    }
}

/// The buffer's first data, if it has one with memory that floats can be
/// read from. // RT
///
/// # Safety
/// `b` is null or a buffer of the library's, valid through the cycle.
unsafe fn first_data<'a>(b: *mut pw_buffer) -> Option<&'a mut spa_data> {
    // SAFETY: the caller's; a buffer's datas are `n_datas` long.
    unsafe {
        let buffer = b.as_ref()?.buffer.as_mut()?;
        if buffer.n_datas == 0 {
            return None;
        }
        let data = buffer.datas.as_mut()?;
        let aligned = data.data as usize % align_of::<f32>() == 0;
        (!data.data.is_null() && aligned).then_some(data)
    }
}

/// An output buffer's first `frames`, or as many as it holds; its chunk then
/// says so. // RT
///
/// # Safety
/// As `first_data`; nothing else uses the buffer's memory through the cycle.
pub unsafe fn out_slice<'a>(b: *mut pw_buffer, frames: u32) -> Option<&'a mut [f32]> {
    // SAFETY: the caller's.
    let data = unsafe { first_data(b) }?;
    let n = frames.min(data.maxsize / 4);
    // SAFETY: the chunk is null or the data's own.
    if let Some(chunk) = unsafe { data.chunk.as_mut() } {
        chunk.offset = 0;
        chunk.size = n * 4;
        chunk.stride = 4;
        chunk.flags = 0;
    }
    // SAFETY: `n` floats fit in the mapped `maxsize` bytes.
    Some(unsafe { std::slice::from_raw_parts_mut(data.data.cast::<f32>(), n as usize) })
}

/// What an input buffer's chunk holds, at most `frames`. // RT
///
/// # Safety
/// As `first_data`.
pub unsafe fn in_slice<'a>(b: *mut pw_buffer, frames: u32) -> Option<&'a [f32]> {
    // SAFETY: the caller's.
    let data = unsafe { first_data(b) }?;
    // SAFETY: the chunk is null or the data's own.
    let chunk = unsafe { data.chunk.as_ref() }?;
    let offset = chunk.offset.min(data.maxsize) & !3;
    let size = chunk.size.min(data.maxsize - offset);
    let n = frames.min(size / 4);
    // SAFETY: `offset` and `n` floats after it lie in the mapped memory, and
    // the offset keeps the alignment.
    Some(unsafe {
        let start = data.data.cast::<u8>().add(offset as usize).cast::<f32>();
        std::slice::from_raw_parts(start, n as usize)
    })
}

/// What the filter's callbacks share: the ports, the renderer's slot, the
/// ports' latencies and the cycles' rate and block. Freed only after
/// `pw_filter_destroy`, off the audio thread.
struct FilterData<R: Render> {
    lib: &'static Lib,
    tloop: *mut pw_thread_loop,
    hook: UnsafeCell<spa_hook>,
    /// Left and right; then one per input channel. Fixed before `connect`.
    outs: [*mut c_void; 2],
    ins: Vec<*mut c_void>,
    slot: Slot<R>,
    lat: Latencies,
    watch: Watch,
    alarms: Arc<Alarms>,
    /// The filter has been paused or streaming.
    connected: AtomicBool,
}

impl<R: Render> FilterData<R> {
    const EVENTS: pw_filter_events = pw_filter_events {
        state_changed: Some(on_state::<R>),
        param_changed: Some(on_param::<R>),
        process: Some(on_process::<R>),
        ..pw_filter_events::EMPTY
    };

    fn port_of(&self, port_data: *mut c_void) -> Option<Port> {
        if let Some(k) = self.outs.iter().position(|p| *p == port_data) {
            return Some(Port::Output(k));
        }
        self.ins
            .iter()
            .position(|p| *p == port_data)
            .map(Port::Input)
    }
}

/// # Safety
/// `data` is the filter's `FilterData`, which outlives the filter.
unsafe fn filter_data<'a, R: Render>(data: *mut c_void) -> &'a FilterData<R> {
    // SAFETY: the caller's.
    unsafe { &*data.cast::<FilterData<R>>() }
}

unsafe extern "C" fn on_state<R: Render>(
    data: *mut c_void,
    _old: pw_filter_state,
    state: pw_filter_state,
    _error: *const c_char,
) {
    // SAFETY: the library passes what we gave it.
    let d = unsafe { filter_data::<R>(data) };
    let was = d.connected.load(Ordering::Relaxed);
    if state == PW_FILTER_STATE_ERROR || (state == PW_FILTER_STATE_UNCONNECTED && was) {
        d.alarms.lost.store(true, Ordering::Relaxed);
    }
    if state == PW_FILTER_STATE_PAUSED || state == PW_FILTER_STATE_STREAMING {
        d.connected.store(true, Ordering::Relaxed);
    }
    // SAFETY: on the loop's thread, with its lock.
    unsafe { super::client::signal(d.lib, d.tloop) };
}

unsafe extern "C" fn on_param<R: Render>(
    data: *mut c_void,
    port_data: *mut c_void,
    id: u32,
    param: *const spa_pod,
) {
    // SAFETY: the library passes what we gave it, and a whole pod or null.
    let (d, pod) = unsafe { (filter_data::<R>(data), param.as_ref()) };
    let (Some(pod), Some(port)) = (pod, d.port_of(port_data)) else {
        return;
    };
    if id != SPA_PARAM_Latency {
        return;
    }
    let len = size_of::<spa_pod>() + pod.size as usize;
    // SAFETY: a pod is its header and `size` bytes of body, in one piece.
    let bytes = unsafe { std::slice::from_raw_parts(param.cast::<u8>(), len) };
    if let Some(latency) = read_latency(bytes) {
        d.lat.set(port, &latency);
    }
}

/// One graph cycle, on PipeWire's real-time thread. // RT
unsafe extern "C" fn on_process<R: Render>(data: *mut c_void, position: *mut spa_io_position) {
    // SAFETY: the library passes what we gave it, and a position or null.
    let (d, position) = unsafe { (filter_data::<R>(data), position.as_ref()) };
    let clock = position.map(|p| clock_of(&p.clock));
    let frames = clock.map_or(0, |c| c.duration);
    let lib = d.lib;
    // SAFETY: our ports; a dequeued buffer is ours until it is queued.
    let out_bufs = d.outs.map(|p| unsafe { (lib.pw_filter_dequeue_buffer)(p) });
    // SAFETY: as above.
    let mut outs = out_bufs.map(|b| unsafe { out_slice(b, frames) });
    let mut in_bufs: [*mut pw_buffer; MAX_INPUT_CHANNELS] = [null_mut(); MAX_INPUT_CHANNELS];
    let mut ins: [Option<&[f32]>; MAX_INPUT_CHANNELS] = [None; MAX_INPUT_CHANNELS];
    for ((port, buf), input) in d.ins.iter().zip(&mut in_bufs).zip(&mut ins) {
        // SAFETY: as above.
        *buf = unsafe { (lib.pw_filter_dequeue_buffer)(*port) };
        // SAFETY: as above.
        *input = unsafe { in_slice(*buf, frames) };
    }
    match clock {
        Some(clock) => {
            d.watch.cycle(&clock);
            let ins = ins.get(..d.ins.len()).unwrap_or(&[]);
            run(&d.slot, &clock, &d.lat, &mut outs, ins);
        }
        None => silence(&mut outs),
    }
    let ports = d.outs.iter().zip(out_bufs.iter());
    for (port, buf) in ports.chain(d.ins.iter().zip(in_bufs.iter())) {
        if !buf.is_null() {
            // SAFETY: dequeued from this port in this cycle.
            unsafe { (lib.pw_filter_queue_buffer)(*port, *buf) };
        }
    }
}

/// An open stream: the connection, our filter and what its callbacks share.
struct Stream<R: Render> {
    conn: ManuallyDrop<Connection>,
    filter: *mut pw_filter,
    data: NonNull<FilterData<R>>,
    /// The default output is followed.
    follow: bool,
    /// Input with no device chosen follows the default input.
    follow_input: bool,
    /// `DeviceLost` was reported.
    lost: bool,
    /// A cycle may hold the renderer for good: nothing is ended, all is
    /// leaked, so that closing never waits for it.
    dead: bool,
}

impl<R: Render> Stream<R> {
    fn data(&self) -> &FilterData<R> {
        // SAFETY: freed only in `drop`.
        unsafe { self.data.as_ref() }
    }
}

impl<R: Render> Drop for Stream<R> {
    fn drop(&mut self) {
        if self.dead {
            return;
        }
        self.conn.stop_loop();
        // SAFETY: the loop's thread is stopped. `pw_filter_destroy` takes the
        // node off the real-time thread and waits for that, so no callback
        // runs after it; then what they shared is ours, and the connection
        // ends the rest.
        unsafe {
            (self.conn.lib().pw_filter_destroy)(self.filter);
            drop(Box::from_raw(self.data.as_ptr()));
            ManuallyDrop::drop(&mut self.conn);
        }
    }
}

/// Live audio through PipeWire. `R` is the renderer: the engine's, or a
/// test's.
pub struct PipeWireBackend<R: Render = Renderer> {
    info: Option<StreamInfo>,
    stream: Option<Stream<R>>,
    running: bool,
}

// SAFETY: the raw pointers are the stream's own, used by one thread at a
// time through `&mut self`; the library's threads reach only what the
// callbacks share, which is made for it.
unsafe impl<R: Render> Send for PipeWireBackend<R> {}

impl<R: Render> std::fmt::Debug for PipeWireBackend<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PipeWireBackend")
            .field("info", &self.info)
            .field("running", &self.running)
            .finish_non_exhaustive()
    }
}

impl<R: Render> Default for PipeWireBackend<R> {
    fn default() -> Self {
        PipeWireBackend::new()
    }
}

impl<R: Render> PipeWireBackend<R> {
    /// A closed backend.
    pub fn new() -> PipeWireBackend<R> {
        PipeWireBackend {
            info: None,
            stream: None,
            running: false,
        }
    }

    /// What `open` found, as the events since have changed it.
    pub fn info(&self) -> Option<&StreamInfo> {
        self.info.as_ref()
    }

    /// PipeWire's real-time thread has no workgroup to join.
    pub fn workgroup(&self) -> Option<Arc<dyn RtWorkgroup>> {
        None
    }

    /// Stops (if running) and ends the stream; the renderer, if it came
    /// back.
    pub fn close(&mut self) -> Option<R> {
        let renderer = self.stop_render().ok();
        self.stream = None;
        self.info = None;
        renderer
    }

    /// Opens the device `cfg` names, as [`AudioBackend::open`].
    pub fn open_stream(&mut self, cfg: &AudioConfig) -> Result<StreamInfo, BackendError> {
        drop(self.close());
        let start = Instant::now();
        let deadline = start + OPEN_LIMIT;
        let conn = Connection::connect(deadline)?;
        let (out, input) = conn.lock().with_state(|s| pick(&s.graph, cfg))?;
        let n_in = input
            .as_ref()
            .map_or(0, |i| i.outputs.len().min(MAX_INPUT_CHANNELS));
        let (filter, data) = make_filter::<R>(&conn.lock(), cfg, n_in)?;
        let stream = Stream {
            conn: ManuallyDrop::new(conn),
            filter,
            data,
            follow: cfg.device.is_none(),
            follow_input: cfg.input_enabled && cfg.input_device.is_none(),
            lost: false,
            dead: false,
        };
        link(&stream, &out, input.as_ref(), n_in, deadline)?;
        let (rate, block) = wait_for_cycles(&stream, cfg, deadline)?;
        // The ports' latencies come after the first cycles, if at all.
        stream.conn.lock().round_trip(deadline)?;
        let lat = &stream.data().lat;
        let (playback, capture) = (lat.playback(block, rate), lat.capture(n_in, block, rate));
        let names = input.map(|i| i.outputs.iter().take(n_in).map(|p| p.name()).collect());
        let info = StreamInfo {
            device_name: out.name,
            sample_rate: f64::from(rate),
            buffer_frames: block,
            channels: 2,
            input_channels: n_in as u32,
            input_channel_names: names.unwrap_or_default(),
            input_latency_frames: if n_in > 0 {
                device_part(capture, block)
            } else {
                0
            },
            output_latency_frames: device_part(playback, block),
        };
        self.stream = Some(stream);
        self.info = Some(info.clone());
        Ok(info)
    }

    /// Hands the renderer to the cycles, as [`AudioBackend::start`].
    pub fn start_render(&mut self, renderer: R) -> Result<(), BackendError> {
        let stream = self.stream.as_ref().ok_or(BackendError::NoDevice)?;
        if self.running {
            return Err(BackendError::Os {
                call: "start (already running)",
                status: -1,
            });
        }
        let inputs = self.info.as_ref().map_or(0, |i| i.input_channels as usize);
        let ctx = Box::new(RtContext::new(renderer, inputs));
        match stream.data().slot.put(ctx) {
            Ok(()) => {
                self.running = true;
                Ok(())
            }
            // The slot is dead: only a new `open` gives another.
            Err(ctx) => {
                drop(ctx);
                Err(BackendError::Os {
                    call: "pipewire start",
                    status: -1,
                })
            }
        }
    }

    /// Takes the renderer back, as [`AudioBackend::stop`]. When no cycle
    /// gives it back within a second, it is left to the cycle for good.
    pub fn stop_render(&mut self) -> Result<R, BackendError> {
        let stream = self.stream.as_mut().ok_or(BackendError::NoDevice)?;
        if !std::mem::replace(&mut self.running, false) {
            return Err(BackendError::NoDevice);
        }
        match stream.data().slot.take(STOP_LIMIT) {
            Some(ctx) => Ok(ctx.into_renderer()),
            None => {
                stream.dead = true;
                Err(BackendError::Os {
                    call: "pipewire stop",
                    status: TIMED_OUT,
                })
            }
        }
    }

    /// What happened since the last call, as [`AudioBackend::take_events`].
    pub fn poll_events(&mut self) -> Vec<BackendEvent> {
        let mut events = Vec::new();
        let (Some(stream), Some(info)) = (self.stream.as_mut(), self.info.as_mut()) else {
            return events;
        };
        let alarms = stream.conn.alarms();
        if alarms.lost.swap(false, Ordering::Relaxed) && !stream.lost {
            stream.lost = true;
            events.push(BackendEvent::DeviceLost);
        }
        if alarms.default_changed.swap(false, Ordering::Relaxed) && stream.follow {
            events.push(BackendEvent::DefaultDeviceChanged);
        }
        if alarms.default_input_changed.swap(false, Ordering::Relaxed) && stream.follow_input {
            events.push(BackendEvent::DefaultInputChanged);
        }
        let settled = stream.data().watch.settled(CHANGE_CYCLES);
        events.extend(changes(info, settled));
        events
    }
}

/// Makes our filter, its ports and its listener, and connects it.
fn make_filter<R: Render>(
    locked: &Locked<'_>,
    cfg: &AudioConfig,
    n_in: usize,
) -> Result<(*mut pw_filter, NonNull<FilterData<R>>), BackendError> {
    let conn = locked.connection();
    let lib = conn.lib();
    let props = filter_props(cfg);
    let props: Vec<(&str, &str)> = props.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // SAFETY: the loop is locked and the core live; the properties are the
    // filter's from here on.
    let filter =
        unsafe { (lib.pw_filter_new)(conn.core(), c"VizDAW".as_ptr(), properties(lib, &props)) };
    if filter.is_null() {
        return Err(BackendError::Os {
            call: "pw_filter_new",
            status: -1,
        });
    }
    let fail = |call| {
        // SAFETY: made above, never connected; no callback can run.
        unsafe { (lib.pw_filter_destroy)(filter) };
        Err(BackendError::Os { call, status: -1 })
    };
    let add_port = |direction: pw_direction, name: String| {
        let props = [("format.dsp", AUDIO_PORT), ("port.name", name.as_str())];
        // SAFETY: as above; the port's data is the library's.
        unsafe {
            (lib.pw_filter_add_port)(
                filter,
                direction,
                PW_FILTER_PORT_FLAG_MAP_BUFFERS,
                0,
                properties(lib, &props),
                null_mut(),
                0,
            )
        }
    };
    let outs = [
        add_port(PW_DIRECTION_OUTPUT, "out_1".to_owned()),
        add_port(PW_DIRECTION_OUTPUT, "out_2".to_owned()),
    ];
    let ins: Vec<*mut c_void> = (1..=n_in)
        .map(|k| add_port(PW_DIRECTION_INPUT, format!("in_{k}")))
        .collect();
    if outs.iter().chain(&ins).any(|p| p.is_null()) {
        return fail("pw_filter_add_port");
    }
    let data = NonNull::from(Box::leak(Box::new(FilterData::<R> {
        lib,
        tloop: conn.thread_loop(),
        hook: UnsafeCell::new(blank_hook()),
        outs,
        ins,
        slot: Slot::default(),
        lat: Latencies::default(),
        watch: Watch::default(),
        alarms: Arc::clone(conn.alarms()),
        connected: AtomicBool::new(false),
    })));
    let flags = PW_FILTER_FLAG_RT_PROCESS | PW_FILTER_FLAG_CUSTOM_LATENCY;
    // SAFETY: the data stays in place until after `pw_filter_destroy`; the
    // table is a constant.
    let connected = unsafe {
        let hook = data.as_ref().hook.get();
        let events: &'static pw_filter_events = &FilterData::<R>::EVENTS;
        (lib.pw_filter_add_listener)(filter, hook, events, data.as_ptr().cast());
        (lib.pw_filter_connect)(filter, flags, null_mut(), 0)
    };
    if connected < 0 {
        let failed = fail("pw_filter_connect");
        // SAFETY: the filter is gone, and its callbacks with it.
        drop(unsafe { Box::from_raw(data.as_ptr()) });
        return failed;
    }
    Ok((filter, data))
}

/// Waits for our ports, links them, and waits until every link is active.
fn link<R: Render>(
    stream: &Stream<R>,
    out: &DeviceNode,
    input: Option<&DeviceNode>,
    n_in: usize,
    deadline: Instant,
) -> Result<(), BackendError> {
    let locked = stream.conn.lock();
    let lib = stream.conn.lib();
    let wanted = 2 + input.map_or(0, |i| i.outputs.len().min(n_in));
    let mut me = SPA_ID_INVALID;
    locked.wait_for(deadline, "pipewire ports", |l| {
        // SAFETY: the loop is locked and the filter live.
        me = unsafe { (lib.pw_filter_get_node_id)(stream.filter) };
        let ready = me != SPA_ID_INVALID;
        Ok(ready && l.with_state(|s| s.graph.links(me, out, input).len()) == wanted)
    })?;
    let pairs = locked.with_state(|s| s.graph.links(me, out, input));
    for (output_port, input_port) in pairs {
        locked.link(output_port, input_port)?;
    }
    locked.wait_for(deadline, "pipewire links", Locked::links_are_active)?;
    locked.with_state(|s| {
        s.watched = std::iter::once(out.id).chain(input.map(|i| i.id)).collect();
        s.follow = (stream.follow).then(|| out.uid.clone());
        let linked = input.map(|i| i.uid.clone());
        s.follow_input = (stream.follow_input).then(|| (out.uid.clone(), linked));
    });
    stream.data().watch.links_are_active();
    Ok(())
}

/// Polls the cycles until they say what the graph runs at.
fn wait_for_cycles<R: Render>(
    stream: &Stream<R>,
    cfg: &AudioConfig,
    deadline: Instant,
) -> Result<(u32, u32), BackendError> {
    let linked = Instant::now();
    let asked = (asked_rate(cfg), cfg.buffer_frames);
    // As the connection read it: the system's own setting beats ours.
    let forced = stream.conn.lock().with_state(|s| s.forced);
    let data = stream.data();
    loop {
        if data.alarms.lost.load(Ordering::Relaxed) {
            let locked = stream.conn.lock();
            let error = locked.with_state(|s| s.errors.first().map(|(id, res, _)| (*id, *res)));
            return Err(error.map_or(BackendError::NoDevice, |(id, res)| error_of(id, res)));
        }
        let settled = data.watch.settled(OPEN_CYCLES);
        if let Some(found) = settle(settled, asked, forced, linked.elapsed()) {
            return Ok(found);
        }
        if Instant::now() >= deadline {
            // What they say is better than nothing.
            return settled.ok_or(BackendError::Os {
                call: "pipewire cycles",
                status: TIMED_OUT,
            });
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

impl AudioBackend for PipeWireBackend<Renderer> {
    fn open(&mut self, cfg: &AudioConfig) -> Result<StreamInfo, BackendError> {
        self.open_stream(cfg)
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), BackendError> {
        self.start_render(renderer)
    }

    fn stop(&mut self) -> Result<Renderer, BackendError> {
        self.stop_render()
    }

    fn take_events(&mut self) -> Vec<BackendEvent> {
        self.poll_events()
    }
}

impl<R: Render> Drop for PipeWireBackend<R> {
    fn drop(&mut self) {
        drop(self.close());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipewire::ffi::{spa_buffer, spa_chunk, spa_fraction};
    use crate::pipewire::graph::{GraphEvent, Props};
    use std::ptr::null_mut;

    fn cfg(rate: Option<f64>, buffer: Option<u32>) -> AudioConfig {
        AudioConfig {
            sample_rate: rate,
            buffer_frames: buffer,
            ..AudioConfig::default()
        }
    }

    fn get<'a>(props: &'a [(&str, String)], key: &str) -> Option<&'a str> {
        let mut found = props.iter().filter(|(k, _)| *k == key);
        let first = found.next().map(|(_, v)| v.as_str());
        assert!(found.next().is_none(), "{key} once");
        first
    }

    #[test]
    fn the_filter_says_what_it_is_and_forces_what_is_asked() {
        let plain = filter_props(&cfg(None, None));
        for (key, value) in [
            ("node.name", "VizDAW"),
            ("node.description", "VizDAW"),
            ("media.type", "Audio"),
            ("media.category", "Duplex"),
            ("media.role", "Production"),
            ("node.autoconnect", "false"),
            ("node.always-process", "true"),
            ("node.pause-on-idle", "false"),
        ] {
            assert_eq!(get(&plain, key), Some(value), "{key}");
        }
        for key in [
            "node.latency",
            "node.force-quantum",
            "node.rate",
            "node.force-rate",
        ] {
            assert_eq!(get(&plain, key), None, "{key} only when asked");
        }
        let block = filter_props(&cfg(None, Some(128)));
        assert_eq!(get(&block, "node.latency"), Some("128/48000"));
        assert_eq!(get(&block, "node.force-quantum"), Some("128"));
        assert_eq!(get(&block, "node.lock-quantum"), Some("true"));
        assert_eq!(get(&block, "node.rate"), None);
        let both = filter_props(&cfg(Some(44_100.0), Some(256)));
        assert_eq!(get(&both, "node.latency"), Some("256/44100"));
        assert_eq!(get(&both, "node.rate"), Some("1/44100"));
        assert_eq!(get(&both, "node.force-rate"), Some("44100"));
        let rate = filter_props(&cfg(Some(48_000.0), None));
        assert_eq!(get(&rate, "node.force-rate"), Some("48000"));
        assert_eq!(get(&rate, "node.force-quantum"), None);
    }

    fn props(items: &[(&str, &str)]) -> Props {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// A Duplex test device, a sink with no ports, a codec sink and source
    /// of one card (41), and a USB source of another.
    fn graph() -> GraphModel {
        let mut g = GraphModel::default();
        let mut node = |id: u32, name: &str, class: &str, device: &str, prio: &str| {
            let p = props(&[
                ("media.class", class),
                ("node.name", name),
                ("node.description", &name.to_uppercase()),
                ("device.id", device),
                ("priority.session", prio),
            ]);
            g.apply(GraphEvent::Node { id, props: p });
        };
        node(10, "duplex", "Audio/Duplex", "", "2000");
        node(20, "empty", "Audio/Sink", "", "0");
        node(30, "codec.out", "Audio/Sink", "41", "1000");
        node(40, "codec.in", "Audio/Source", "41", "1000");
        node(50, "usb.in", "Audio/Source", "42", "500");
        let ports = [
            (11, 10, "in", 0, "FL"),
            (12, 10, "in", 1, "FR"),
            (13, 10, "out", 0, "FL"),
            (14, 10, "out", 1, "FR"),
            (31, 30, "in", 0, "FL"),
            (32, 30, "in", 1, "FR"),
            (41, 40, "out", 0, "FL"),
            (51, 50, "out", 0, "AUX0"),
        ];
        for (id, node, dir, index, channel) in ports {
            let p = props(&[
                ("node.id", &node.to_string()),
                ("port.direction", dir),
                ("port.id", &index.to_string()),
                ("audio.channel", channel),
            ]);
            g.apply(GraphEvent::Port { id, props: p });
        }
        g
    }

    fn picked(c: &AudioConfig) -> Result<(u32, Option<u32>), BackendError> {
        pick(&graph(), c).map(|(o, i)| (o.id, i.map(|i| i.id)))
    }

    #[test]
    fn the_devices_are_picked_by_the_settings() {
        let mut c = AudioConfig::default();
        assert_eq!(picked(&c), Ok((10, None)), "the default, without input");
        c.device = Some("codec.out".into());
        assert_eq!(picked(&c), Ok((30, None)));
        c.device = Some("CODEC.OUT".into());
        assert_eq!(picked(&c), Ok((30, None)), "by its description");
        c.input_enabled = true;
        assert_eq!(picked(&c), Ok((30, Some(40))), "its own card's input");
        c.input_device = Some("usb.in".into());
        assert_eq!(picked(&c), Ok((30, Some(50))));
        c.input_device = Some("codec.out".into());
        assert_eq!(picked(&c), Ok((30, Some(40))), "the output named: its own");
        c.input_device = Some("gone".into());
        assert_eq!(picked(&c), Err(BackendError::NoDevice), "never another");
        c.device = Some("duplex".into());
        c.input_device = None;
        assert_eq!(picked(&c), Ok((10, Some(10))), "a Duplex is its own input");
        c.device = Some("empty".into());
        assert_eq!(
            picked(&c),
            Err(BackendError::NoDevice),
            "nothing to play to"
        );
        c.device = Some("gone".into());
        assert_eq!(picked(&c), Err(BackendError::NoDevice));
    }

    #[test]
    fn open_takes_what_was_asked_or_after_a_second_what_runs() {
        let asked = (Some(48_000), Some(256));
        let early = Duration::from_millis(100);
        let free = Forced::default();
        assert_eq!(settle(None, asked, free, early), None);
        assert_eq!(settle(None, asked, free, SETTLE_LIMIT), None, "no cycles");
        assert_eq!(
            settle(Some((48_000, 256)), asked, free, early),
            Some((48_000, 256))
        );
        assert_eq!(
            settle(Some((48_000, 1024)), asked, free, early),
            None,
            "wait on"
        );
        assert_eq!(
            settle(Some((48_000, 1024)), asked, free, SETTLE_LIMIT),
            Some((48_000, 1024)),
            "then as it is"
        );
        assert_eq!(settle(Some((44_100, 256)), asked, free, early), None);
        assert_eq!(
            settle(Some((44_100, 64)), (None, None), free, early),
            Some((44_100, 64))
        );
    }

    /// Task 4 review Minor 2: what the system forces is not waited for.
    #[test]
    fn a_forced_rate_or_block_is_taken_at_once() {
        let asked = (Some(44_100), Some(128));
        let early = Duration::from_millis(100);
        let both = Forced {
            rate: Some(48_000),
            block: Some(1024),
        };
        assert_eq!(
            settle(Some((48_000, 1024)), asked, both, early),
            Some((48_000, 1024))
        );
        // Each one forced alone: the other is still waited for.
        let rate = Forced {
            rate: Some(48_000),
            block: None,
        };
        assert_eq!(
            settle(Some((48_000, 128)), asked, rate, early),
            Some((48_000, 128))
        );
        assert_eq!(settle(Some((48_000, 1024)), asked, rate, early), None);
        let block = Forced {
            rate: None,
            block: Some(1024),
        };
        assert_eq!(
            settle(Some((44_100, 1024)), asked, block, early),
            Some((44_100, 1024))
        );
        assert_eq!(settle(Some((48_000, 1024)), asked, block, early), None);
        // The cycles not there yet: wait on.
        assert_eq!(settle(Some((44_100, 128 * 2)), asked, both, early), None);
    }

    fn info() -> StreamInfo {
        StreamInfo {
            device_name: "d".into(),
            sample_rate: 48_000.0,
            buffer_frames: 256,
            channels: 2,
            input_channels: 0,
            input_channel_names: vec![],
            input_latency_frames: 0,
            output_latency_frames: 0,
        }
    }

    #[test]
    fn a_new_rate_or_block_is_reported_once() {
        let mut i = info();
        assert!(changes(&mut i, None).is_empty());
        assert!(changes(&mut i, Some((48_000, 256))).is_empty());
        assert_eq!(
            changes(&mut i, Some((48_000, 1024))),
            [BackendEvent::BufferSizeChanged(1024)]
        );
        assert!(
            changes(&mut i, Some((48_000, 1024))).is_empty(),
            "known now"
        );
        assert_eq!(
            changes(&mut i, Some((44_100, 128))),
            [
                BackendEvent::SampleRateChanged(44_100.0),
                BackendEvent::BufferSizeChanged(128)
            ]
        );
        assert_eq!((i.sample_rate, i.buffer_frames), (44_100.0, 128));
    }

    #[test]
    fn the_clock_is_read_as_a_cycle() {
        let c = spa_io_clock {
            flags: 0,
            id: 7,
            name: [0; 64],
            nsec: 123,
            rate: spa_fraction {
                num: 1,
                denom: 44_100,
            },
            position: 1000,
            duration: u64::from(u32::MAX) + 5,
            delay: 0,
            rate_diff: 1.0,
            next_nsec: 0,
        };
        let clock = clock_of(&c);
        assert_eq!(
            (
                clock.id,
                clock.nsec,
                clock.rate,
                clock.position,
                clock.duration
            ),
            (7, 123, 44_100, 1000, u32::MAX)
        );
    }

    /// A buffer of `maxsize` bytes over `memory`, its chunk saying `chunk`.
    struct Fake {
        memory: Vec<f32>,
        chunk: spa_chunk,
        data: spa_data,
        buffer: spa_buffer,
        pw: pw_buffer,
    }

    impl Fake {
        fn new(maxsize: u32, chunk: (u32, u32)) -> Box<Fake> {
            let mut f = Box::new(Fake {
                memory: vec![7.0; 64],
                chunk: spa_chunk {
                    offset: chunk.0,
                    size: chunk.1,
                    stride: 0,
                    flags: 0,
                },
                data: spa_data {
                    r#type: 0,
                    flags: 0,
                    fd: -1,
                    mapoffset: 0,
                    maxsize,
                    data: null_mut(),
                    chunk: null_mut(),
                },
                buffer: spa_buffer {
                    n_metas: 0,
                    n_datas: 1,
                    metas: null_mut(),
                    datas: null_mut(),
                },
                pw: pw_buffer { buffer: null_mut() },
            });
            for (k, x) in f.memory.iter_mut().enumerate() {
                *x = k as f32;
            }
            f.data.data = f.memory.as_mut_ptr().cast();
            f.data.chunk = &raw mut f.chunk;
            f.buffer.datas = &raw mut f.data;
            f.pw.buffer = &raw mut f.buffer;
            f
        }
    }

    #[test]
    fn an_output_is_never_written_past_its_buffer() {
        let mut f = Fake::new(64 * 4, (0, 0));
        // SAFETY: the fake lives through the test.
        let out = unsafe { out_slice(&raw mut f.pw, 1000) }.unwrap();
        assert_eq!(out.len(), 64, "at most maxsize / 4");
        assert_eq!(
            (f.chunk.size, f.chunk.stride, f.chunk.offset),
            (64 * 4, 4, 0)
        );
        let mut f = Fake::new(64 * 4, (0, 0));
        // SAFETY: as above.
        let out = unsafe { out_slice(&raw mut f.pw, 10) }.unwrap();
        assert_eq!(out.len(), 10);
        assert_eq!(f.chunk.size, 40, "the chunk says what was written");
        let mut f = Fake::new(10, (0, 0));
        // SAFETY: as above.
        assert_eq!(unsafe { out_slice(&raw mut f.pw, 10) }.unwrap().len(), 2);
    }

    #[test]
    fn an_input_is_what_its_chunk_holds() {
        let mut f = Fake::new(64 * 4, (8, 16 * 4));
        // SAFETY: the fake lives through the test.
        let input = unsafe { in_slice(&raw mut f.pw, 100) }.unwrap();
        assert_eq!(
            input,
            (2..18).map(|k| k as f32).collect::<Vec<_>>(),
            "from its offset"
        );
        // SAFETY: as above.
        assert_eq!(
            unsafe { in_slice(&raw mut f.pw, 4) }.unwrap(),
            [2.0, 3.0, 4.0, 5.0]
        );
        let mut f = Fake::new(64 * 4, (60 * 4, 100 * 4));
        // SAFETY: as above.
        assert_eq!(
            unsafe { in_slice(&raw mut f.pw, 100) }.unwrap().len(),
            4,
            "in the memory"
        );
        let mut f = Fake::new(64 * 4, (1000 * 4, 4));
        // SAFETY: as above.
        assert_eq!(unsafe { in_slice(&raw mut f.pw, 100) }.unwrap().len(), 0);
    }

    #[test]
    fn a_buffer_without_memory_is_none() {
        // SAFETY: null is allowed.
        assert!(unsafe { out_slice(null_mut(), 10) }.is_none());
        let mut f = Fake::new(64 * 4, (0, 64));
        f.data.data = null_mut();
        // SAFETY: the fake lives through the test.
        assert!(unsafe { out_slice(&raw mut f.pw, 10) }.is_none());
        let mut f = Fake::new(64 * 4, (0, 64));
        f.buffer.n_datas = 0;
        // SAFETY: as above.
        assert!(unsafe { in_slice(&raw mut f.pw, 10) }.is_none());
        let mut f = Fake::new(64 * 4, (0, 64));
        f.data.data = f.data.data.cast::<u8>().wrapping_add(1).cast();
        // SAFETY: as above; not aligned, so never read.
        assert!(unsafe { in_slice(&raw mut f.pw, 10) }.is_none());
        let mut f = Fake::new(64 * 4, (0, 64));
        f.data.chunk = null_mut();
        // SAFETY: as above.
        assert!(
            unsafe { in_slice(&raw mut f.pw, 10) }.is_none(),
            "no chunk, no input"
        );
        // SAFETY: as above.
        assert_eq!(unsafe { out_slice(&raw mut f.pw, 10) }.unwrap().len(), 10);
    }

    #[test]
    fn opening_without_the_library_says_so() {
        if cfg!(target_os = "macos") {
            let mut backend = PipeWireBackend::<Renderer>::new();
            let err = backend.open(&AudioConfig::default()).err();
            let words = crate::pipewire::ffi::NO_LIBRARY.to_owned();
            assert_eq!(err, Some(BackendError::Unavailable(words)));
            assert!(backend.info().is_none() && backend.workgroup().is_none());
            assert!(backend.take_events().is_empty());
            assert_eq!(backend.stop().err(), Some(BackendError::NoDevice));
        }
    }
}
