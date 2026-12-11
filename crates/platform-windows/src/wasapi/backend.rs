//! `WasapiBackend`: a shared-mode, event-driven WASAPI stream, 32-bit float
//! stereo out and the input endpoint's channels in, rendered on a thread of
//! its own ("vizdaw-wasapi") in the MMCSS "Pro Audio" task.

use super::com::{
    Com, MtaUsage, Registration, WAVE_FORMAT_EXTENSIBLE, activate, drop_in_mta, enumerator, failed,
    in_mta, mix_format, os, read_devices_with,
};
use super::model::{Endpoint, Following, Notice, channel_names, event_for};
use super::period::{InputFifo, Period, PeriodContext, render_period};
use super::plan::{Client, Periods, asked_rate, stream_flags, stream_plan};
use crate::clock::hns_to_ns;
use crate::rt::promote_current_thread;
use core_engine::backend::{
    AudioBackend, AudioConfig, BackendEvent, MAX_INPUT_CHANNELS, StreamInfo,
};
use core_engine::error::BackendError;
use core_engine::pool::RtWorkgroup;
use core_engine::render::Renderer;
use core_engine::seam::Render;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_EVENT, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_SERVICE_NOT_RUNNING,
    AUDCLNT_SHAREMODE_SHARED, IAudioCaptureClient, IAudioClient, IAudioClient3, IAudioClock,
    IAudioRenderClient, IMMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::{HSTRING, Interface};

/// How long `stop` waits for the render thread to give the renderer back.
const STOP_LIMIT: Duration = Duration::from_secs(1);
/// `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`: the capture side is read on the
/// render side's events, so it has no event of its own.
const EVENTCALLBACK: u32 = 0x0004_0000;
/// The capture buffer: 100 ms, in 100 ns units.
const CAPTURE_BUFFER_HNS: i64 = 1_000_000;
/// The input FIFO holds this many render buffers.
const FIFO_BUFFERS: usize = 4;
/// The output's speakers: front left and front right.
const STEREO_MASK: u32 = 0x3;
/// `WaitForMultipleObjects` woke on the stop event (the second handle).
const STOP_WOKE: WAIT_EVENT = WAIT_EVENT(WAIT_OBJECT_0.0 + 1);
/// What every stream carries: 32-bit float.
const FLOAT_BITS: u16 = 32;

/// A Win32 event, closed when dropped.
#[derive(Debug)]
struct Event(HANDLE);

// SAFETY: an event handle is a kernel object that any thread may wait on,
// set or close.
unsafe impl Send for Event {}
// SAFETY: as above; `SetEvent` and the waits are thread-safe.
unsafe impl Sync for Event {}

impl Event {
    /// An unsignalled event; `manual`: it stays set until reset.
    fn new(manual: bool) -> Result<Event, BackendError> {
        // SAFETY: no security attributes and no name.
        unsafe { CreateEventW(None, manual, false, None) }
            .map(Event)
            .map_err(|e| os("CreateEventW", e.code()))
    }

    fn set(&self) {
        // SAFETY: the handle is live until `drop`.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: made by `CreateEventW`, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `frames` long at `rate`, from 100 ns units.
fn hns_frames(hns: i64, rate: u32) -> u32 {
    let frames = i128::from(hns.max(0)) * i128::from(rate) / 10_000_000;
    u32::try_from(frames).unwrap_or(u32::MAX)
}

/// The float format at `rate` with `channels` of `mask`.
fn float_format(rate: u32, channels: u16, mask: u32) -> WAVEFORMATEXTENSIBLE {
    let block = channels.saturating_mul(FLOAT_BITS / 8);
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate.saturating_mul(u32::from(block)),
            nBlockAlign: block,
            wBitsPerSample: FLOAT_BITS,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: FLOAT_BITS,
        },
        dwChannelMask: mask,
        SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
    }
}

/// The format as the calls take it.
fn as_ex(fmt: &WAVEFORMATEXTENSIBLE) -> *const WAVEFORMATEX {
    std::ptr::from_ref(fmt).cast()
}

/// The capture side of a stream.
struct Capture {
    client: IAudioClient,
    reader: IAudioCaptureClient,
    /// The channels of a frame (at most `MAX_INPUT_CHANNELS`).
    channels: usize,
    /// The capture engine's period: the packets come this long.
    period: u32,
}

/// What the render thread and the backend share: the WASAPI objects of an
/// open stream.
struct Stream {
    client: IAudioClient,
    render: IAudioRenderClient,
    clock: IAudioClock,
    capture: Option<Capture>,
    /// Set by WASAPI each period.
    event: Event,
    /// The render buffer, in frames.
    buffer_total: u32,
    /// The stream's rate.
    rate: u32,
    /// The period, in frames.
    period_frames: u32,
    /// The stream latency out, in frames.
    out_latency: u32,
    /// The input's latency in frames: the capture stream's, plus `prefill`.
    in_latency: u32,
    /// The silence the input FIFO starts with: one capture period and one
    /// render period, so a render period never waits on a packet still on
    /// its way. 0 without input.
    prefill: u32,
}

// SAFETY: the stream's COM objects are made in the MTA (`open_stream` runs
// on an `in_mta` thread, whatever the caller's apartment), and only MTA
// threads call or release them: the render thread (which joins the MTA
// first) and the `in_mta` thread that `Open` is dropped on. Objects of the
// MTA need no marshaling between its threads, and the open stream's
// `MtaUsage` keeps the MTA alive between those threads. Other threads only
// move the `Arc` and read its plain fields; they make no COM call.
unsafe impl Send for Stream {}
// SAFETY: as above; shared only through `Arc` between the backend and the
// render thread, and only the render thread calls into the objects while
// it runs.
unsafe impl Sync for Stream {}

impl Stream {
    /// Stops both sides and drops what they held. // not RT
    fn halt(&self) {
        // SAFETY: live clients; `Stop` and `Reset` on a stopped one are
        // harmless.
        unsafe {
            let _ = self.client.Stop();
            let _ = self.client.Reset();
            if let Some(c) = &self.capture {
                let _ = c.client.Stop();
                let _ = c.client.Reset();
            }
        }
    }
}

/// The thread of a started stream.
struct Running<R> {
    thread: JoinHandle<()>,
    stop: Arc<Event>,
    back: Receiver<R>,
}

/// The COM side of an open stream, released in the MTA. Fields drop in
/// order: the listener, the stream, then the MTA they need.
struct Held {
    _registration: Registration,
    stream: Arc<Stream>,
    _mta: MtaUsage,
}

/// An open stream and what follows it.
struct Open {
    /// Always there until `drop`.
    held: Option<Held>,
    following: Following,
    notices: rtrb::Consumer<Notice>,
    /// The render thread found the device gone.
    lost: Arc<AtomicBool>,
    /// `DeviceLost` was reported.
    reported: bool,
}

impl Drop for Open {
    fn drop(&mut self) {
        // The last references to the COM objects are released in the MTA,
        // whatever apartment the caller is in.
        if let Some(held) = self.held.take() {
            drop_in_mta(held);
        }
    }
}

/// Live audio through WASAPI, in shared mode. `R` is the renderer: the
/// engine's, or a test's.
pub struct WasapiBackend<R: Render = Renderer> {
    info: Option<StreamInfo>,
    open: Option<Open>,
    running: Option<Running<R>>,
}

impl<R: Render> std::fmt::Debug for WasapiBackend<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WasapiBackend")
            .field("info", &self.info)
            .field("running", &self.running.is_some())
            .finish_non_exhaustive()
    }
}

impl<R: Render + 'static> Default for WasapiBackend<R> {
    fn default() -> Self {
        WasapiBackend::new()
    }
}

impl<R: Render + 'static> WasapiBackend<R> {
    /// A closed backend.
    pub fn new() -> WasapiBackend<R> {
        WasapiBackend {
            info: None,
            open: None,
            running: None,
        }
    }

    /// What `open` found.
    pub fn info(&self) -> Option<&StreamInfo> {
        self.info.as_ref()
    }

    /// MMCSS schedules the render thread; there is no workgroup to join.
    pub fn workgroup(&self) -> Option<Arc<dyn RtWorkgroup>> {
        None
    }

    /// Stops (if running) and ends the stream; the renderer, if it came
    /// back.
    pub fn close(&mut self) -> Option<R> {
        let renderer = self.stop_render().ok();
        self.open = None;
        self.info = None;
        renderer
    }

    /// Opens the device `cfg` names, as [`AudioBackend::open`].
    pub fn open_stream(&mut self, cfg: &AudioConfig) -> Result<StreamInfo, BackendError> {
        drop(self.close());
        let (info, open) = in_mta(|| open_in_mta(cfg))?;
        self.open = Some(open);
        self.info = Some(info.clone());
        Ok(info)
    }

    /// Hands the renderer to a new render thread, as
    /// [`AudioBackend::start`].
    pub fn start_render(&mut self, renderer: R) -> Result<(), BackendError> {
        let open = self.open.as_ref().ok_or(BackendError::NoDevice)?;
        if self.running.is_some() {
            return Err(BackendError::Os {
                call: "start (already running)",
                status: -1,
            });
        }
        let held = open.held.as_ref().ok_or(BackendError::NoDevice)?;
        let stream = Arc::clone(&held.stream);
        let inputs = stream.capture.as_ref().map_or(0, |c| c.channels);
        let ctx = PeriodContext::new(renderer, inputs);
        let prefill = stream.prefill as usize;
        let capacity = ((stream.buffer_total as usize).max(1) * FIFO_BUFFERS).max(prefill * 2);
        let mut fifo = InputFifo::new(inputs, capacity);
        if inputs > 0 {
            fifo.prefill(prefill);
        }
        let stop = Arc::new(Event::new(true)?);
        let (tx, back) = sync_channel(1);
        let thread = {
            let (stop, lost) = (Arc::clone(&stop), Arc::clone(&open.lost));
            std::thread::Builder::new()
                .name("vizdaw-wasapi".into())
                .spawn(move || {
                    let com = Com::init();
                    run(stream, ctx, fifo, &stop, &lost, &tx);
                    drop(com);
                })
                .map_err(|_| BackendError::Os {
                    call: "spawn vizdaw-wasapi",
                    status: -1,
                })?
        };
        self.running = Some(Running { thread, stop, back });
        Ok(())
    }

    /// Takes the renderer back, as [`AudioBackend::stop`]. When the thread
    /// does not give it back within a second, the thread is left detached
    /// with it and the stream is let go.
    pub fn stop_render(&mut self) -> Result<R, BackendError> {
        let running = self.running.take().ok_or(BackendError::NoDevice)?;
        running.stop.set();
        match running.back.recv_timeout(STOP_LIMIT) {
            Ok(renderer) => {
                let _ = running.thread.join();
                Ok(renderer)
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                // Keep nothing: the thread holds its own reference to the
                // stream and ends with it, whenever it does.
                drop(running.thread);
                self.open = None;
                self.info = None;
                Err(BackendError::Os {
                    call: "wasapi stop (the render thread did not stop within 1 s; it is left detached)",
                    status: -1,
                })
            }
        }
    }

    /// What happened since the last call, as [`AudioBackend::take_events`]:
    /// a lost device once, a new default output while it is followed.
    pub fn poll_events(&mut self) -> Vec<BackendEvent> {
        let mut events = Vec::new();
        let Some(open) = self.open.as_mut() else {
            return events;
        };
        let mut lost = open.lost.load(Ordering::Relaxed);
        while let Ok(n) = open.notices.pop() {
            match event_for(&n, &open.following) {
                Some(BackendEvent::DeviceLost) => lost = true,
                Some(e) if !events.contains(&e) => events.push(e),
                _ => {}
            }
        }
        if lost && !open.reported {
            open.reported = true;
            events.insert(0, BackendEvent::DeviceLost);
        }
        events
    }
}

/// `open_stream`'s COM part, on an MTA thread: the stream, its listener
/// and what it says it is.
fn open_in_mta(cfg: &AudioConfig) -> Result<(StreamInfo, Open), BackendError> {
    let mta = MtaUsage::hold()?;
    let en = enumerator()?;
    let devices = read_devices_with(&en)?;
    let out = devices.pick_output(cfg.device.as_deref())?;
    let input = if cfg.input_enabled {
        devices.pick_input(cfg.input_device.as_deref())?
    } else {
        None
    };
    let (output, plan) = open_output(&en, out, cfg)?;
    let rate = output.rate;
    let capture = match input {
        Some(ep) => open_capture(&en, ep, rate)?,
        None => None,
    };
    let n_in = capture.as_ref().map_or(0, |c| c.0.channels);
    let buffer_frames = match plan {
        Client::LowLatency { period_frames } => period_frames,
        Client::Converting { .. } => output.buffer_total,
    };
    let prefill = capture
        .as_ref()
        .map_or(0, |(c, _)| c.period.saturating_add(buffer_frames));
    let in_latency = capture
        .as_ref()
        .map_or(0, |(_, latency)| latency.saturating_add(prefill));
    let shown = devices
        .outputs()
        .into_iter()
        .find(|d| d.uid == out.id)
        .map_or_else(|| out.name.clone(), |d| d.name);
    let names = input.map_or_else(Vec::new, |ep| {
        let mask = if n_in == ep.channels as usize {
            ep.channel_mask
        } else {
            0
        };
        channel_names(mask, n_in as u32)
    });
    let info = StreamInfo {
        device_name: shown,
        sample_rate: f64::from(rate),
        buffer_frames,
        channels: 2,
        input_channels: n_in as u32,
        input_channel_names: names,
        input_latency_frames: if n_in > 0 {
            in_latency.saturating_add(buffer_frames)
        } else {
            0
        },
        output_latency_frames: output.out_latency.saturating_add(buffer_frames),
    };
    let stream = Stream {
        capture: capture.map(|(c, _)| c),
        in_latency,
        prefill,
        period_frames: buffer_frames,
        ..output
    };
    let (registration, notices) = Registration::register(&en)?;
    let following = Following {
        output_id: out.id.clone(),
        input_id: input.map(|i| i.id.clone()),
        follows_default: cfg.device.is_none(),
    };
    let open = Open {
        held: Some(Held {
            _registration: registration,
            stream: Arc::new(stream),
            _mta: mta,
        }),
        following,
        notices,
        lost: Arc::new(AtomicBool::new(false)),
        reported: false,
    };
    Ok((info, open))
}

/// The output client, set up: the stream without its capture side.
fn open_output(
    en: &IMMDeviceEnumerator,
    out: &Endpoint,
    cfg: &AudioConfig,
) -> Result<(Stream, Client), BackendError> {
    let device = device(en, &out.id)?;
    let client = activate(&device)?;
    let mix = mix_format(&client)?;
    let asked = asked_rate(cfg, mix.rate);
    let fmt = float_format(asked, 2, STEREO_MASK);
    let client3 = client.cast::<IAudioClient3>().ok();
    let periods = client3.as_ref().and_then(|c3| engine_periods(c3, &fmt));
    let periods_or_device = match periods {
        Some(p) => p,
        None => device_periods(&client, mix.rate)?,
    };
    let plan = stream_plan(
        asked,
        mix.rate,
        cfg.buffer_frames,
        periods_or_device,
        periods.is_some(),
    );
    // A low-latency stream Windows refuses (the engine's period is held by
    // another stream) is opened again, converting.
    let (client, plan) = match (plan, client3) {
        (Client::LowLatency { period_frames }, Some(c3)) => {
            // SAFETY: a live client and a format that lives for the call.
            let r = unsafe {
                c3.InitializeSharedAudioStream(
                    stream_flags(&plan),
                    period_frames,
                    as_ex(&fmt),
                    None,
                )
            };
            match r {
                Ok(()) => (client, plan),
                Err(_) => {
                    let plan =
                        stream_plan(asked, mix.rate, cfg.buffer_frames, periods_or_device, false);
                    (initialize(&activate(&device)?, &plan, &fmt)?, plan)
                }
            }
        }
        _ => (initialize(&client, &plan, &fmt)?, plan),
    };
    let event = Event::new(false)?;
    // SAFETY: an initialized, event-driven client; the event outlives it
    // (both are in the stream).
    unsafe { client.SetEventHandle(event.0) }.map_err(|e| failed("SetEventHandle", &e))?;
    // SAFETY: an initialized client.
    let buffer_total =
        unsafe { client.GetBufferSize() }.map_err(|e| failed("GetBufferSize", &e))?;
    // SAFETY: as above.
    let latency =
        unsafe { client.GetStreamLatency() }.map_err(|e| failed("GetStreamLatency", &e))?;
    // SAFETY: as above.
    let render: IAudioRenderClient =
        unsafe { client.GetService() }.map_err(|e| failed("GetService(render)", &e))?;
    // SAFETY: as above.
    let clock: IAudioClock =
        unsafe { client.GetService() }.map_err(|e| failed("GetService(clock)", &e))?;
    let stream = Stream {
        client,
        render,
        clock,
        capture: None,
        event,
        buffer_total,
        rate: asked,
        period_frames: buffer_total,
        out_latency: hns_frames(latency, asked),
        in_latency: 0,
        prefill: 0,
    };
    Ok((stream, plan))
}

/// `Initialize` in shared mode for `plan` (the converting form).
fn initialize(
    client: &IAudioClient,
    plan: &Client,
    fmt: &WAVEFORMATEXTENSIBLE,
) -> Result<IAudioClient, BackendError> {
    let buffer_hns = match plan {
        Client::Converting { buffer_hns } => *buffer_hns,
        Client::LowLatency { .. } => 0,
    };
    // SAFETY: a live client and a format that lives for the call.
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            stream_flags(plan),
            buffer_hns,
            0,
            as_ex(fmt),
            None,
        )
    }
    .map_err(|e| failed("IAudioClient::Initialize", &e))?;
    Ok(client.clone())
}

/// The engine's periods for `fmt`, through `IAudioClient3`.
fn engine_periods(c3: &IAudioClient3, fmt: &WAVEFORMATEXTENSIBLE) -> Option<Periods> {
    let (mut default, mut fundamental, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: a live client, a format for the call, four writable u32s.
    unsafe {
        c3.GetSharedModeEnginePeriod(
            as_ex(fmt),
            &mut default,
            &mut fundamental,
            &mut min,
            &mut max,
        )
    }
    .ok()?;
    Some(Periods {
        default_frames: default,
        fundamental_frames: fundamental,
        min_frames: min,
        max_frames: max,
    })
}

/// The device's own period, as `Periods`, when `IAudioClient3` is not
/// there.
fn device_periods(client: &IAudioClient, mix_rate: u32) -> Result<Periods, BackendError> {
    let mut hns = 0i64;
    // SAFETY: a live client; one writable i64, the other not asked for.
    unsafe { client.GetDevicePeriod(Some(&mut hns), None) }
        .map_err(|e| failed("GetDevicePeriod", &e))?;
    let frames = hns_frames(hns, mix_rate).max(1);
    Ok(Periods {
        default_frames: frames,
        fundamental_frames: frames,
        min_frames: frames,
        max_frames: frames,
    })
}

/// The endpoint `id`.
fn device(
    en: &IMMDeviceEnumerator,
    id: &str,
) -> Result<windows::Win32::Media::Audio::IMMDevice, BackendError> {
    // SAFETY: a live enumerator; the id lives for the call.
    unsafe { en.GetDevice(&HSTRING::from(id)) }.map_err(|e| {
        if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
            BackendError::NoDevice
        } else {
            failed("GetDevice", &e)
        }
    })
}

/// The capture side for `ep` at `rate`, Windows converting, polled on the
/// render events; with its latency in frames. `None`: it has no channels.
fn open_capture(
    en: &IMMDeviceEnumerator,
    ep: &Endpoint,
    rate: u32,
) -> Result<Option<(Capture, u32)>, BackendError> {
    let channels = (ep.channels as usize).min(MAX_INPUT_CHANNELS);
    if channels == 0 {
        return Ok(None);
    }
    let device = device(en, &ep.id)?;
    let client = activate(&device)?;
    let mask = if channels == ep.channels as usize {
        ep.channel_mask
    } else {
        0
    };
    let fmt = float_format(rate, channels as u16, mask);
    let convert = Client::Converting {
        buffer_hns: CAPTURE_BUFFER_HNS,
    };
    let flags = stream_flags(&convert) & !EVENTCALLBACK;
    // SAFETY: a live client and a format that lives for the call.
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            CAPTURE_BUFFER_HNS,
            0,
            as_ex(&fmt),
            None,
        )
    }
    .map_err(|e| failed("IAudioClient::Initialize (capture)", &e))?;
    // SAFETY: an initialized client.
    let latency =
        unsafe { client.GetStreamLatency() }.map_err(|e| failed("GetStreamLatency", &e))?;
    // SAFETY: as above.
    let reader: IAudioCaptureClient =
        unsafe { client.GetService() }.map_err(|e| failed("GetService(capture)", &e))?;
    let mut engine_hns = 0i64;
    // SAFETY: a live client; one writable i64, the other not asked for.
    unsafe { client.GetDevicePeriod(Some(&mut engine_hns), None) }
        .map_err(|e| failed("GetDevicePeriod (capture)", &e))?;
    let capture = Capture {
        client,
        reader,
        channels,
        period: hns_frames(engine_hns, rate).max(1),
    };
    Ok(Some((capture, hns_frames(latency, rate))))
}

/// The device went away, or the stream can no longer run (the audio
/// service stopped, or its resources were taken back).
fn invalidated(e: &windows::core::Error) -> bool {
    let code = e.code();
    code == AUDCLNT_E_DEVICE_INVALIDATED
        || code == AUDCLNT_E_SERVICE_NOT_RUNNING
        || code == AUDCLNT_E_RESOURCES_INVALIDATED
}

/// The render thread: starts the stream, runs a period per event until it
/// is told to stop, and gives the renderer back. A lost device sets `lost`
/// and the thread idles until it is stopped.
fn run<R: Render>(
    stream: Arc<Stream>,
    mut ctx: PeriodContext<R>,
    mut fifo: InputFifo,
    stop: &Event,
    lost: &AtomicBool,
    back: &SyncSender<R>,
) {
    let period_ns =
        hns_to_ns(u64::from(stream.period_frames) * 10_000_000 / u64::from(stream.rate.max(1)));
    // Without MMCSS the stream still plays, at normal priority.
    let _ = promote_current_thread(period_ns);
    // Four periods, in whole milliseconds, at least one.
    let timeout_ms =
        u32::try_from((period_ns * 4).div_ceil(1_000_000).max(1)).unwrap_or(INFINITE - 1);
    if start(&stream).is_ok() {
        let handles = [stream.event.0, stop.0];
        loop {
            // SAFETY: both handles are live events for the loop (the stream
            // and `stop` outlive it).
            let woke = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
            if woke == WAIT_OBJECT_0 {
                if let Err(e) = period(&stream, &mut ctx, &mut fifo) {
                    if invalidated(&e) {
                        break;
                    }
                }
            } else if woke == WAIT_TIMEOUT {
                continue;
            } else if woke == STOP_WOKE {
                stream.halt();
                let _ = back.send(ctx.into_renderer());
                return;
            } else {
                // The wait itself failed: no more periods will come.
                break;
            }
        }
    }
    // The device is gone (or never started): say so and idle until stopped.
    lost.store(true, Ordering::Relaxed);
    // SAFETY: `stop` is a live event.
    let _ = unsafe { WaitForSingleObject(stop.0, INFINITE) };
    stream.halt();
    let _ = back.send(ctx.into_renderer());
}

/// Starts both sides.
fn start(stream: &Stream) -> windows::core::Result<()> {
    // SAFETY: initialized clients, started once per run.
    unsafe {
        if let Some(c) = &stream.capture {
            c.client.Start()?;
        }
        stream.client.Start()
    }
}

/// One period: the capture packets into the FIFO, then the render buffer
/// filled. // RT
fn period<R: Render>(
    stream: &Stream,
    ctx: &mut PeriodContext<R>,
    fifo: &mut InputFifo,
) -> windows::core::Result<()> {
    let mut discontinuity = false;
    if let Some(c) = &stream.capture {
        discontinuity = drain(c, fifo)?;
    }
    // SAFETY: an initialized, started client.
    let padding = unsafe { stream.client.GetCurrentPadding() }?;
    let frames = stream.buffer_total.saturating_sub(padding);
    if frames == 0 {
        return Ok(());
    }
    let (mut position, mut qpc) = (0u64, 0u64);
    // SAFETY: a live clock; two writable u64s.
    unsafe { stream.clock.GetPosition(&mut position, Some(&mut qpc)) }?;
    // SAFETY: `frames` fit in the buffer (its size less the padding).
    let data = unsafe { stream.render.GetBuffer(frames) }?;
    let p = Period {
        qpc_ns: hns_to_ns(qpc),
        frames,
        rate: stream.rate,
        playback_latency: padding.saturating_add(stream.out_latency),
        capture_latency: stream.in_latency,
        discontinuity,
    };
    if !data.is_null() {
        // SAFETY: WASAPI gave `frames` frames of our format (two f32
        // channels, 4-byte aligned) at `data`, ours until `ReleaseBuffer`.
        let out =
            unsafe { std::slice::from_raw_parts_mut(data.cast::<f32>(), frames as usize * 2) };
        render_period(ctx, &p, out, fifo);
    }
    // SAFETY: releases what `GetBuffer` gave, written in full.
    unsafe { stream.render.ReleaseBuffer(frames, 0) }
}

/// Every capture packet waiting, into `fifo`; whether one said there was a
/// gap. // RT
fn drain(c: &Capture, fifo: &mut InputFifo) -> windows::core::Result<bool> {
    let mut gap = false;
    loop {
        // SAFETY: an initialized, started capture client.
        let next = unsafe { c.reader.GetNextPacketSize() }?;
        if next == 0 {
            return Ok(gap);
        }
        let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
        // SAFETY: three writable locals; the positions are not asked for.
        unsafe {
            c.reader
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
        }?;
        let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
        gap |= flags & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32) != 0;
        if !data.is_null() && frames > 0 {
            // SAFETY: WASAPI gave `frames` frames of our capture format
            // (`channels` f32s each) at `data`, ours until `ReleaseBuffer`.
            let samples = unsafe {
                std::slice::from_raw_parts(data.cast::<f32>(), frames as usize * c.channels)
            };
            fifo.push_interleaved(samples, silent);
        }
        // SAFETY: releases what `GetBuffer` gave.
        unsafe { c.reader.ReleaseBuffer(frames) }?;
    }
}

impl AudioBackend for WasapiBackend<Renderer> {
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

impl<R: Render> Drop for WasapiBackend<R> {
    fn drop(&mut self) {
        if let Some(running) = self.running.take() {
            running.stop.set();
            // The renderer is dropped here, off the render thread.
            if running.back.recv_timeout(STOP_LIMIT).is_ok() {
                let _ = running.thread.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_float_format_says_what_it_carries() {
        let f = float_format(44_100, 2, STEREO_MASK);
        let ex = f.Format;
        assert_eq!(
            (ex.wFormatTag, ex.nChannels, ex.nSamplesPerSec),
            (WAVE_FORMAT_EXTENSIBLE, 2, 44_100)
        );
        assert_eq!((ex.nBlockAlign, ex.nAvgBytesPerSec), (8, 352_800));
        assert_eq!({ ex.cbSize }, 22);
        assert_eq!({ f.dwChannelMask }, 3);
        assert_eq!({ f.SubFormat }, KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
    }

    #[test]
    fn the_backend_is_send() {
        fn send<T: Send>() {}
        send::<WasapiBackend<Renderer>>();
    }

    #[test]
    fn hns_become_frames() {
        assert_eq!(hns_frames(100_000, 48_000), 480);
        assert_eq!(hns_frames(-5, 48_000), 0);
        assert_eq!(hns_frames(i64::MAX, u32::MAX), u32::MAX);
    }
}
