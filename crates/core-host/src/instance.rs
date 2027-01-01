//! The plugin abstraction (spec §5, Plan Ruling 1): a main-thread
//! [`PluginInstance`] that activates into a real-time [`AudioProcessor`],
//! and the [`PluginFormat`] that makes instances (AU on macOS, CLAP
//! everywhere).

use crate::error::HostError;
use crate::info::PluginInfo;
use crate::process::ProcessCtx;
use core_engine::backend::StereoBuf;
use core_engine::graph::ProcessStatus;
use core_model::mixer::{ParamId, PluginRef};
use std::any::Any;
use std::ffi::c_void;
use std::path::PathBuf;

/// The real-time half of an active plugin. Moved to the render threads;
/// used by one thread at a time.
pub trait AudioProcessor: Send {
    /// Processes one block. `Error` counts as a faulty block (spec §7).
    /// // RT
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus;
    /// Clears voices, delay memory and envelopes. // RT
    fn reset(&mut self);
    /// As `EffectNode::needs_exact_wraps`: it keeps time by the song.
    fn needs_exact_wraps(&self) -> bool {
        false
    }
    /// As `EffectNode::set_ports`. // RT
    fn set_ports(&mut self, mask: u8) {
        let _ = mask;
    }
    /// As `EffectNode::read_port`. // RT
    fn read_port(&mut self, port: u16, out: &mut StereoBuf, frames: usize) -> bool {
        let _ = (port, out, frames);
        false
    }
    /// As `EffectNode::close_port`. // RT
    fn close_port(&mut self, port: u16) -> bool {
        let _ = port;
        false
    }
    /// As `EffectNode::open_ports`. // RT
    fn open_ports(&mut self) {}
}

/// What an instance asked for since the last [`PluginInstance::idle`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InstanceEvents {
    /// The plugin wants to be deactivated and activated again (CLAP
    /// `request_restart`, e.g. after a latency change).
    pub restart: bool,
    /// Its latency changed (read again after the next activation).
    pub latency_changed: bool,
    /// Its parameter list or values changed outside a gesture.
    pub params_changed: bool,
    /// Its state changed in a way the host should save (CLAP
    /// `state.mark_dirty`).
    pub state_dirty: bool,
    /// Its open editor resized itself (CLAP `gui.request_resize`, accepted
    /// and clamped by its `adjust_size`) to this size in logical points:
    /// the window should follow. A refused request reports nothing.
    pub editor_resize: Option<(u32, u32)>,
}

/// A plug-in's own presets (plan 5f-4 Ruling 7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Presets {
    /// Their names, in the plug-in's order.
    pub names: Vec<String>,
    /// The one loaded, when the plug-in says.
    pub current: Option<usize>,
}

/// How a plugin answered [`PluginInstance::set_offline`] (plan 5f-2
/// Ruling 7, Ruling T3-1: a bounce reports only `RealtimeRequired` and
/// `Refused`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineRender {
    /// It took the mode it was asked for (in a bounce host: it renders
    /// offline).
    Taken,
    /// It has no render mode to switch (no CLAP `render` extension; an AU
    /// that answers `kAudioUnitErr_InvalidProperty`): it renders the same
    /// either way.
    NoOfflineMode,
    /// It declares a hard real-time requirement (CLAP
    /// `has_hard_realtime_requirement`, a hardware proxy) and was not
    /// switched: it renders in real time only.
    RealtimeRequired,
    /// It has a render mode but declined or failed to switch (CLAP `set`
    /// returned false; an AU's other errors): it renders in real time.
    Refused,
}

/// The native window system plug-in editors embed in here: `"cocoa"` on
/// macOS, `"x11"` on Linux (also under XWayland), `"win32"` on Windows, and
/// `""` elsewhere. A [`ParentView`] is that system's view.
pub fn editor_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "cocoa"
    } else if cfg!(target_os = "linux") {
        "x11"
    } else if cfg!(windows) {
        "win32"
    } else {
        ""
    }
}

/// The native view an editor attaches to: an `NSView *` on macOS, an X11
/// window ID (cast to a pointer) on Linux, an `HWND` on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParentView(pub(crate) *mut c_void);

impl ParentView {
    /// Wraps the native parent view.
    ///
    /// # Safety
    /// `view` must be a valid `NSView *` on macOS, an X11 window ID on
    /// Linux, or an `HWND` on Windows, that stays alive until the editor it
    /// is passed to is closed.
    pub unsafe fn new(view: *mut c_void) -> ParentView {
        ParentView(view)
    }

    /// The native view (for format hosts outside this crate).
    pub fn as_ptr(self) -> *mut c_void {
        self.0
    }
}

/// A plugin's own editor. Main thread only.
///
/// Every size here is in logical points, on every platform: a format whose
/// window API counts physical pixels (CLAP on X11) converts with the scale
/// given to [`PluginEditor::set_scale`].
pub trait PluginEditor {
    /// The backing scale (physical pixels per point) of the window the
    /// editor will open in; non-finite or non-positive values count as 1.
    /// Call it before [`PluginEditor::open`]: it applies at the next open
    /// (for CLAP, between `create` and `set_parent`, in the order the gui
    /// extension asks; a window API that already works in points, Cocoa,
    /// gets no `set_scale`). To follow a window to a screen with another
    /// scale, set it and open again. The default ignores it (AU editors
    /// are sized in points by AppKit).
    fn set_scale(&mut self, scale: f64) {
        let _ = scale;
    }
    /// Attaches the editor to `parent` and shows it; returns its size in
    /// points. Never runs a nested run loop: an editor whose view arrives
    /// asynchronously (AU v3) answers [`HostError::Opening`] until it is
    /// there, and a later `open` (with the parent of that call) attaches
    /// it; `close` abandons the wait.
    fn open(&mut self, parent: ParentView) -> Result<(u32, u32), HostError>;
    /// Asks for a new size in points; returns the size in points the
    /// plugin accepted.
    fn resize(&mut self, width: u32, height: u32) -> Result<(u32, u32), HostError>;
    /// Whether the user may resize it.
    fn can_resize(&mut self) -> bool;
    /// Hides and detaches it (also on drop).
    fn close(&mut self);
}

/// The main-thread half of a plugin. Not `Send`: CLAP and AppKit tie it to
/// the thread that made it (Plan Ruling 1).
pub trait PluginInstance {
    /// Ports, parameters, latency and tail as of the last activation.
    fn info(&self) -> &PluginInfo;
    /// Allocates for `sample_rate` and blocks of up to `max_frames` and
    /// hands out the processor. Fails while a processor is out.
    fn activate(
        &mut self,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Box<dyn AudioProcessor>, HostError>;
    /// Takes the processor back and frees what `activate` allocated.
    fn deactivate(&mut self, processor: Box<dyn AudioProcessor>);
    /// Whether a processor is out.
    fn is_active(&self) -> bool;
    /// The plugin's full state.
    fn save_state(&mut self) -> Result<Vec<u8>, HostError>;
    /// Parameters whose latest value [`PluginInstance::save_state`] does
    /// not hold yet. A VST3 component takes values only in a processed
    /// block, so values set before its first block are in its controller
    /// but not in its state. A capture keeps these in the document's
    /// overlay, so a saved song still has them. None by default.
    fn unsaved_params(&mut self) -> Vec<ParamId> {
        Vec::new()
    }
    /// Restores a state from [`PluginInstance::save_state`].
    fn load_state(&mut self, data: &[u8]) -> Result<(), HostError>;
    /// [`PluginInstance::load_state`] by a caller that holds the state the
    /// plug-in has now and loads it back after a refusal: a format that
    /// saves that state itself to do so (VST3) need not. After an error the
    /// plug-in may have part of `data`.
    fn load_state_over(&mut self, data: &[u8]) -> Result<(), HostError> {
        self.load_state(data)
    }
    /// Sets parameters while inactive (load: state first, then the
    /// overlay, spec §4). Active instances get values through the
    /// processor instead.
    fn set_params(&mut self, values: &[(ParamId, f64)]) -> Result<(), HostError>;
    /// A parameter's current value, when the plugin reports one.
    fn param_value(&mut self, id: ParamId) -> Option<f64>;
    /// The parameters the host sets a step away and back before activating
    /// it a second time, so a plug-in that rebuilds its processing only
    /// when a value changes does not come back flat (plan 6g Task 5). Only
    /// the bundled Multi-Q names any, as a CLAP or an AU (its continuous,
    /// writable ones): a nudge could change another plug-in's latency and
    /// restart it again and again.
    fn values_to_refresh(&self) -> Vec<ParamId> {
        Vec::new()
    }
    /// The plugin's editor, if it has one.
    fn editor(&mut self) -> Option<&mut dyn PluginEditor>;
    /// Main-thread servicing (`host_idle`, 60 Hz): runs callbacks the
    /// plugin asked for and reports what it requested.
    fn idle(&mut self) -> InstanceEvents;

    /// Parameter events from the plugin's UI that reach the host on the
    /// main thread (AU listeners); CLAP reports them from `process`.
    fn gestures(&mut self) -> Vec<crate::process::ParamEvent> {
        Vec::new()
    }

    /// The plug-in's own presets (plan 5f-4 Ruling 7); none by default.
    fn presets(&mut self) -> Presets {
        Presets::default()
    }

    /// [`PluginInstance::presets`], the current one as if the instance
    /// already held `coming`: values sent to its processor that no block
    /// has carried yet.
    fn presets_with(&mut self, coming: &[(ParamId, f64)]) -> Presets {
        let _ = coming;
        self.presets()
    }

    /// Loads preset `index` of [`PluginInstance::presets`].
    fn load_preset(&mut self, index: usize) -> Result<(), HostError> {
        let _ = index;
        Err(HostError::StateRejected(
            "this plug-in has no presets".into(),
        ))
    }

    /// Asks the plugin to render offline (`on`) or in real time (spec §9.1)
    /// and says how it answered.
    fn set_offline(&mut self, on: bool) -> OfflineRender {
        let _ = on;
        OfflineRender::NoOfflineMode
    }

    /// The slot the plug-in trace ([`crate::trace`]) names this instance
    /// by. The host calls it right after the format made the instance,
    /// before it loads any state; the default does nothing.
    fn set_trace_slot(&mut self, slot: u64) {
        let _ = slot;
    }
}

/// What to load.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadRequest {
    /// The plugin.
    pub plugin: PluginRef,
    /// Where it lives (a CLAP bundle), from the catalog.
    pub path: Option<PathBuf>,
    /// Rate it will be activated at.
    pub sample_rate: f64,
    /// Largest block it will be activated for.
    pub max_frames: u32,
}

/// What a format's loader step made, handed to [`PluginFormat::finish`] on
/// the main thread.
pub struct Prepared(pub Box<dyn Any + Send>);

/// A format's loader step: runs on the loader thread.
pub type PrepareJob = Box<dyn FnOnce() -> Result<Prepared, HostError> + Send>;

/// A plugin format: AU (macOS) or CLAP.
pub trait PluginFormat {
    /// Which format.
    fn format(&self) -> core_model::mixer::PluginFormat;
    /// The part of loading that may run off the main thread (AU v2:
    /// nothing, as the unit is made on the main thread, B-020; AU v3: the
    /// asynchronous instantiation;
    /// CLAP: nothing, Plan Ruling 2).
    fn prepare(&self, req: &LoadRequest) -> PrepareJob;
    /// Finishes on the main thread.
    fn finish(
        &mut self,
        req: &LoadRequest,
        prepared: Prepared,
    ) -> Result<Box<dyn PluginInstance>, HostError>;
}
