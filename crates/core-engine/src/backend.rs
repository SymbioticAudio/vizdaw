//! Platform-neutral backend traits. `platform-macos` implements them with
//! CoreAudio/CoreMIDI; the `offline` module implements them for tests.

use crate::error::BackendError;
use crate::render::Renderer;

/// Largest block any node or renderer is prepared for.
pub const MAX_FRAMES: u32 = 4096;
/// The most device input channels the renderer takes (spec §6.1).
pub const MAX_INPUT_CHANNELS: usize = 64;

/// One block of device input (spec §6.1, §6.3), planar.
#[derive(Debug, Clone, Copy)]
pub struct InputBlock<'a> {
    /// Device input channel `c` is `channels[c]` (at least the block's
    /// frames long); empty while input is closed.
    pub channels: &'a [&'a [f32]],
    /// How much earlier than the output block's first frame is heard its
    /// input's first frame was captured, in frames: the output and input
    /// buffers' sample-time difference plus the output and input
    /// latencies, as the device reports them (spec §6.3).
    pub delay_frames: i64,
}

impl InputBlock<'static> {
    /// No input.
    pub const NONE: InputBlock<'static> = InputBlock {
        channels: &[],
        delay_frames: 0,
    };
}

/// Timing of one block: its first frame reaches the output at
/// `host_time_ns`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockTime {
    /// Host time (nanoseconds) at which the block's first frame is heard.
    pub host_time_ns: u64,
    /// Stream sample rate.
    pub sample_rate: f64,
}

/// What the caller wants from an audio device.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioConfig {
    /// Device name; `None` follows the system default output.
    pub device: Option<String>,
    /// Requested buffer size in frames (32–2048); `None` keeps the device's.
    pub buffer_frames: Option<u32>,
    /// Requested nominal sample rate (the project rate, 5a); `None` keeps
    /// the device's. `StreamInfo::sample_rate` says what it runs at.
    pub sample_rate: Option<f64>,
    /// Open input too (spec §6.1: only while a lane is armed or
    /// monitored).
    pub input_enabled: bool,
    /// The input device: the device's UID, else its name, from older
    /// settings; `None`: the output device's own input when it has one,
    /// else the system's default input device (B-024), followed while
    /// open ([`BackendEvent::DefaultInputChanged`]). On macOS a device
    /// other than the output is joined to it in a private aggregate device.
    pub input_device: Option<String>,
}

/// What a backend opened.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamInfo {
    /// Device display name.
    pub device_name: String,
    /// Nominal sample rate.
    pub sample_rate: f64,
    /// IO buffer size in frames.
    pub buffer_frames: u32,
    /// Output channel count.
    pub channels: u32,
    /// Input channels (0 when input is closed).
    pub input_channels: u32,
    /// The input channels' names, as the device gives them.
    pub input_channel_names: Vec<String>,
    /// Input latency in frames: device + stream latency + safety offset
    /// (spec §6.1).
    pub input_latency_frames: u32,
    /// Output latency in frames, the same way.
    pub output_latency_frames: u32,
}

/// Something that happened to the device, reported by
/// [`AudioBackend::take_events`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BackendEvent {
    /// The device disappeared.
    DeviceLost,
    /// The system default output changed (only when following it).
    DefaultDeviceChanged,
    /// With input open and no input device chosen, a change of the
    /// system's default input means the input now comes from another
    /// device (B-024): the input is to be reopened. The output is not
    /// touched.
    DefaultInputChanged,
    /// The nominal sample rate changed.
    SampleRateChanged(f64),
    /// The IO buffer size changed.
    BufferSizeChanged(u32),
}

/// An audio output device driving a [`Renderer`].
pub trait AudioBackend {
    /// Opens the device (not yet running).
    fn open(&mut self, cfg: &AudioConfig) -> Result<StreamInfo, BackendError>;
    /// Moves the renderer to the real-time thread and starts it.
    fn start(&mut self, renderer: Renderer) -> Result<(), BackendError>;
    /// Stops the device and hands the renderer back (never dropped on the
    /// real-time thread).
    fn stop(&mut self) -> Result<Renderer, BackendError>;
    /// Device events since the last call.
    fn take_events(&mut self) -> Vec<BackendEvent>;
}

/// Planar stereo scratch buffers, allocated once.
#[derive(Debug, Clone)]
pub struct StereoBuf {
    /// Left channel.
    pub left: Box<[f32]>,
    /// Right channel.
    pub right: Box<[f32]>,
}

impl StereoBuf {
    /// Zeroed buffers of `frames` samples per channel.
    pub fn new(frames: u32) -> StereoBuf {
        let n = frames as usize;
        StereoBuf {
            left: vec![0.0; n].into_boxed_slice(),
            right: vec![0.0; n].into_boxed_slice(),
        }
    }

    /// Capacity in frames.
    pub fn capacity(&self) -> u32 {
        u32::try_from(self.left.len().min(self.right.len())).unwrap_or(u32::MAX)
    }

    /// Zeroes the first `frames` samples of both channels. // RT
    pub fn clear(&mut self, frames: u32) {
        let n = (frames as usize).min(self.left.len()).min(self.right.len());
        if let (Some(l), Some(r)) = (self.left.get_mut(..n), self.right.get_mut(..n)) {
            l.fill(0.0);
            r.fill(0.0);
        }
    }
}

/// Transport facts for one block, as of its first frame (plugins read
/// tempo and position from it). A device block rendered in parts gives each
/// part its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockInfo {
    /// The transport is playing.
    pub playing: bool,
    /// Schedule frame of the block's first frame.
    pub frame: u64,
    /// Position in quarter notes (ticks ÷ PPQ; negative in a pickup).
    pub beats: f64,
    /// Tempo in beats per minute.
    pub tempo_bpm: f64,
    /// Device frames since the engine started. It never stands still or
    /// goes back while the stream runs: it moves while the song is stopped
    /// and over frames that were not rendered.
    pub run: u64,
    /// Host time (nanoseconds) at which the block's first frame is heard.
    pub host_time_ns: u64,
    /// The bar line at or before `beats`, in quarter notes.
    pub bar_start_beats: f64,
    /// The length of the meter's beat (its denominator) in quarter notes.
    pub quarters_per_beat: f64,
    /// The meter's numerator.
    pub beats_per_bar: u16,
    /// The position moved since the last block other than by playing: a
    /// Locate, a Play that starts elsewhere, a changed loop or schedule
    /// that moved it, or the loop's wrap.
    pub jumped: bool,
    /// That jump was only the song's own loop wrapping.
    pub wrapped: bool,
    /// How many frames before this block is heard its device input was
    /// captured: `InputBlock::delay_frames` less the user's trim.
    pub input_delay: i64,
    /// Latency of the whole graph in frames.
    pub graph_latency: u64,
    /// How many frames after `run` the sound of this place in the song gets
    /// to the insert that is told this. 0 for instruments.
    pub arrival: u64,
    /// How far ahead of what is heard the strip reads its regions on which
    /// the live audio in this insert's input comes in. 0 without any.
    pub live_lead: u64,
    /// How many frames after a key is played on the beat that is heard the
    /// block is rendered that plays it: the device's buffer and its output
    /// latency.
    pub output_delay: u32,
}

impl Default for BlockInfo {
    fn default() -> BlockInfo {
        BlockInfo {
            playing: false,
            frame: 0,
            beats: 0.0,
            tempo_bpm: 120.0,
            run: 0,
            host_time_ns: 0,
            bar_start_beats: 0.0,
            quarters_per_beat: 1.0,
            beats_per_bar: 4,
            jumped: false,
            wrapped: false,
            input_delay: 0,
            graph_latency: 0,
            arrival: 0,
            live_lead: 0,
            output_delay: 0,
        }
    }
}

/// An instrument hosted inside the engine (the built-in synth, plugin
/// instruments). Every method but `latency` and `outputs` is called on the
/// real-time thread.
pub trait InstrumentNode: Send {
    /// Queues one MIDI 1.0 message (or a whole `F0 … F7` SysEx) at a frame
    /// offset within the next `render` call. // RT
    fn midi(&mut self, offset: u32, msg: &[u8]);
    /// Renders `frames` frames into `out`, replacing its contents. // RT
    fn render(&mut self, frames: u32, out: &mut StereoBuf);
    /// All notes off and controllers reset. // RT
    fn reset(&mut self);
    /// A block of `frames` frames was not rendered (an xrun); nodes that
    /// track time advance by it. // RT
    fn skip(&mut self, frames: u32) {
        let _ = frames;
    }

    /// The plugin instance this node has just bypassed for faults (spec
    /// §7), once; the renderer reports it under that instance. Nodes that
    /// are not plugins never fault. // RT
    fn take_fault(&mut self) -> Option<core_model::ids::PluginInstanceId> {
        None
    }

    /// Automation's value for parameter `param`, normalised 0–1, at `frame`
    /// of the next render; plugin instruments map it to the parameter's
    /// range (Plan 4d Ruling 12). False when the value could not be
    /// queued, so the renderer sends it again on the next run. // RT
    fn automate(&mut self, frame: u32, param: core_model::mixer::ParamId, normalized: f64) -> bool {
        let _ = (frame, param, normalized);
        true
    }

    /// Output latency in frames, read on the control thread when the sink
    /// is created (the DLS synth: 0).
    fn latency(&self) -> u32 {
        0
    }

    /// Number of stereo outputs (1 … 16), read on the control thread when
    /// the sink is created. Output 0 feeds the destination's `Instrument`
    /// strip, output `k` its `InstrumentOutput(_, k)` strip.
    fn outputs(&self) -> u16 {
        1
    }

    /// Renders every output: `outs[k]` is output `k` (`outs.len()` is
    /// [`InstrumentNode::outputs`]). The default renders output 0 with
    /// `render` and silences the rest. // RT
    fn render_outputs(&mut self, frames: u32, outs: &mut [StereoBuf], info: &BlockInfo) {
        let _ = info;
        if let Some((first, rest)) = outs.split_first_mut() {
            self.render(frames, first);
            for o in rest {
                o.clear(frames);
            }
        }
    }
}

/// A timestamped MIDI output. `send` must be wait-free.
pub trait MidiOut: Send {
    /// Queues `msg` for delivery at `host_time_ns`; `false` means it was
    /// dropped because the queue is full. // RT
    fn send(&mut self, host_time_ns: u64, msg: &[u8]) -> bool;
}

/// A MIDI port (a source or a destination) visible to the system.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MidiPortInfo {
    /// Full name: the one shown and saved.
    pub name: String,
    /// The port's own name, which other devices' ports may share (empty:
    /// none). Older projects and settings saved it (`crate::ports`).
    pub short: String,
    /// CoreMIDI unique ID, when known.
    pub unique_id: Option<i32>,
}

/// The system MIDI service.
pub trait MidiBackend {
    /// Destinations that can be opened.
    fn destinations(&self) -> Vec<MidiPortInfo>;
    /// Creates VizDAW's own virtual source.
    fn open_virtual_source(&mut self, name: &str) -> Result<Box<dyn MidiOut>, BackendError>;
    /// Opens an existing destination.
    fn open_destination(&mut self, port: &MidiPortInfo) -> Result<Box<dyn MidiOut>, BackendError>;
}
