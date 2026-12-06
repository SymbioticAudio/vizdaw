//! Every `unsafe` call of the AU host: the AudioUnit C API (which also
//! drives AU v3 components through the system bridge, Plan Ruling 6),
//! CoreFoundation property lists for state, and the AU event listener for
//! UI gestures.

use block2::RcBlock;
use core_host::OfflineRender;
use objc2::rc::{Allocated, Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{MainThreadMarker, msg_send};
use objc2_audio_toolbox::{
    AUListenerDispose, AUParameterListenerRef, AUParameterSet, AUPreset, AURenderCallbackStruct,
    AudioComponent, AudioComponentCopyName, AudioComponentDescription, AudioComponentFindNext,
    AudioComponentFlags, AudioComponentGetDescription, AudioComponentGetVersion,
    AudioComponentInstanceDispose, AudioComponentInstanceNew, AudioComponentInstantiate,
    AudioComponentInstantiationOptions, AudioUnit, AudioUnitAddPropertyListener,
    AudioUnitCocoaViewInfo, AudioUnitEventType, AudioUnitGetParameter, AudioUnitGetProperty,
    AudioUnitGetPropertyInfo, AudioUnitInitialize, AudioUnitParameter, AudioUnitParameterInfo,
    AudioUnitParameterOptions, AudioUnitParameterUnit, AudioUnitPropertyID, AudioUnitRender,
    AudioUnitRenderActionFlags, AudioUnitReset, AudioUnitScope, AudioUnitSetParameter,
    AudioUnitSetProperty, AudioUnitUninitialize, HostCallbackInfo, MusicDeviceMIDIEvent,
    kAudioUnitErr_InvalidProperty, kAudioUnitErr_PropertyNotWritable,
    kAudioUnitProperty_BypassEffect, kAudioUnitProperty_ClassInfo, kAudioUnitProperty_CocoaUI,
    kAudioUnitProperty_CurrentPreset, kAudioUnitProperty_ElementCount,
    kAudioUnitProperty_FactoryPresets, kAudioUnitProperty_HostCallbacks,
    kAudioUnitProperty_LastRenderError, kAudioUnitProperty_Latency,
    kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitProperty_OfflineRender,
    kAudioUnitProperty_ParameterInfo, kAudioUnitProperty_ParameterList,
    kAudioUnitProperty_ParameterValueStrings, kAudioUnitProperty_PresentPreset,
    kAudioUnitProperty_RequestViewController, kAudioUnitProperty_SetRenderCallback,
    kAudioUnitProperty_StreamFormat, kAudioUnitProperty_SupportedNumChannels,
    kAudioUnitProperty_TailTime, kAudioUnitScope_Global,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, AudioTimeStampFlags,
    SMPTETime, SMPTETimeFlags, SMPTETimeType, kAudioFormatFlagIsFloat,
    kAudioFormatFlagIsNonInterleaved, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};
use objc2_core_foundation::{
    CFArray, CFBundle, CFData, CFPropertyList, CFPropertyListCreateData,
    CFPropertyListCreateWithData, CFPropertyListFormat, CFRetained, CFString, CFURL, CGPoint,
    CGRect, CGSize,
};
use std::ffi::CString;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Most channels of one bus VizDAW renders (the graph is stereo).
pub(crate) const MAX_BUS_CHANNELS: usize = 2;

fn os(call: &str, status: i32) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("{call} failed with status {status}"))
    }
}

/// A component (a plugin "class"), as found by enumeration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Component(AudioComponent);

// SAFETY: an `AudioComponent` is an immutable, process-wide registry handle;
// every function taking one is thread-safe.
unsafe impl Send for Component {}

/// What enumeration tells about a component.
#[derive(Debug, Clone)]
pub(crate) struct ComponentInfo {
    pub component: Component,
    pub kind: u32,
    pub subtype: u32,
    pub manufacturer: u32,
    pub name: String,
    pub version: u32,
    pub v3: bool,
}

fn cfstring(s: *const CFString) -> String {
    match NonNull::new(s.cast_mut()) {
        // SAFETY: the caller passes a CFString it owns (+1), released here.
        Some(p) => unsafe { CFRetained::from_raw(p) }.to_string(),
        None => String::new(),
    }
}

/// Every component whose type is one of `types`.
pub(crate) fn components(types: &[u32]) -> Vec<ComponentInfo> {
    let mut out = Vec::new();
    for &kind in types {
        let mut desc = AudioComponentDescription {
            componentType: kind,
            componentSubType: 0,
            componentManufacturer: 0,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        let mut comp: AudioComponent = ptr::null_mut();
        loop {
            // SAFETY: `desc` is a valid description; `comp` is null or a
            // component this loop got from the previous call.
            comp = unsafe { AudioComponentFindNext(comp, NonNull::from(&mut desc)) };
            if comp.is_null() {
                break;
            }
            let mut d = desc;
            let mut name: *const CFString = ptr::null();
            let mut version = 0u32;
            // SAFETY: `comp` is valid; the out-pointers live for the calls.
            let ok = unsafe {
                AudioComponentGetDescription(comp, NonNull::from(&mut d)) == 0
                    && AudioComponentCopyName(comp, NonNull::from(&mut name)) == 0
            };
            // SAFETY: as above.
            unsafe { AudioComponentGetVersion(comp, NonNull::from(&mut version)) };
            if !ok {
                continue;
            }
            out.push(ComponentInfo {
                component: Component(comp),
                kind: d.componentType,
                subtype: d.componentSubType,
                manufacturer: d.componentManufacturer,
                name: cfstring(name),
                version,
                v3: AudioComponentFlags(d.componentFlags)
                    .contains(AudioComponentFlags::IsV3AudioUnit),
            });
        }
    }
    out
}

/// The component with exactly these codes.
pub(crate) fn find(kind: u32, subtype: u32, manufacturer: u32) -> Option<ComponentInfo> {
    components(&[kind])
        .into_iter()
        .find(|c| c.subtype == subtype && c.manufacturer == manufacturer)
}

/// An open AudioUnit instance; disposed on drop.
pub(crate) struct Unit {
    unit: AudioUnit,
    /// What the property listener sets (its refcon), kept alive until the
    /// unit is disposed, which removes the listener.
    notices: Option<Arc<Notices>>,
}

/// The properties the listener watches, by AudioToolbox constant, with the
/// names the plug-in trace gives them. Latency (it restarts the unit) and
/// the [`STATE_NOTICES`] are watched always; the rest only while the trace
/// is on at load.
pub(crate) const WATCHED: [(AudioUnitPropertyID, &str); 14] = [
    (kAudioUnitProperty_ClassInfo, "ClassInfo"),
    (kAudioUnitProperty_ParameterList, "ParameterList"),
    (kAudioUnitProperty_ParameterInfo, "ParameterInfo"),
    (kAudioUnitProperty_StreamFormat, "StreamFormat"),
    (kAudioUnitProperty_ElementCount, "ElementCount"),
    (kAudioUnitProperty_Latency, "Latency"),
    (
        kAudioUnitProperty_SupportedNumChannels,
        "SupportedNumChannels",
    ),
    (
        kAudioUnitProperty_ParameterValueStrings,
        "ParameterValueStrings",
    ),
    (kAudioUnitProperty_TailTime, "TailTime"),
    (kAudioUnitProperty_BypassEffect, "BypassEffect"),
    (kAudioUnitProperty_LastRenderError, "LastRenderError"),
    (kAudioUnitProperty_CurrentPreset, "CurrentPreset"),
    (kAudioUnitProperty_PresentPreset, "PresentPreset"),
    (kAudioUnitProperty_OfflineRender, "OfflineRender"),
];

/// The properties a unit posts when its state changed outside the host's
/// own writes (a preset it loaded itself, from its view or its own preset
/// code): its "values changed" signal (plan b018). Watched always.
pub(crate) const STATE_NOTICES: [AudioUnitPropertyID; 4] = [
    kAudioUnitProperty_PresentPreset,
    kAudioUnitProperty_CurrentPreset,
    kAudioUnitProperty_ClassInfo,
    kAudioUnitProperty_ParameterList,
];

/// What a unit's notices leave for the main thread: shared by the property
/// listener, the parameter listener and the editor. Atomics only, so the
/// property listener can touch it on the audio thread.
#[derive(Debug, Default)]
pub(crate) struct Notices {
    /// The slot the trace names the unit by
    /// ([`core_host::PluginInstance::set_trace_slot`]).
    pub(crate) slot: AtomicU64,
    /// The unit reported a latency change.
    pub(crate) latency: AtomicBool,
    /// The unit posted one of the [`STATE_NOTICES`]: its values may have
    /// changed (`AuInstance::idle` reports and clears it; the host's own
    /// state and preset loads clear it after their call).
    pub(crate) state: AtomicBool,
    /// The unit posted `PresentPreset` or `CurrentPreset`: a preset it
    /// loaded itself, which may change state no parameter value shows (a
    /// name, or state outside its parameters), so its state is to be saved
    /// (`AuInstance::idle` reports it as `state_dirty` and clears it; the
    /// host's own state and preset loads, and its activation, clear it
    /// after their call). Final review Important 1, slice b018.
    pub(crate) preset: AtomicBool,
    /// Notices of each [`WATCHED`] property that arrived off the main
    /// thread, not traced yet (`AuInstance::idle` traces and clears them).
    pub(crate) counts: [AtomicU32; WATCHED.len()],
}

impl Notices {
    /// The trace slot.
    pub(crate) fn slot(&self) -> u64 {
        self.slot.load(Ordering::Relaxed)
    }
}

// SAFETY: an AudioUnit may be used from several threads: the render thread
// renders while the main thread reads properties and parameters (the
// AudioUnit contract); `Unit` adds no unsynchronised state of its own.
unsafe impl Send for Unit {}
// SAFETY: as above.
unsafe impl Sync for Unit {}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: the instance is owned here and nothing renders it any more
        // (the processor holding the other `Arc` is gone).
        unsafe {
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
        }
    }
}

/// Instantiates a v2 component synchronously (any thread, Plan Ruling 2).
pub(crate) fn instantiate_v2(c: Component) -> Result<Unit, String> {
    let mut unit: AudioUnit = ptr::null_mut();
    // SAFETY: `c` is a valid component and `unit` a valid out-pointer.
    os("AudioComponentInstanceNew", unsafe {
        AudioComponentInstanceNew(c.0, NonNull::from(&mut unit))
    })?;
    Ok(Unit {
        unit,
        notices: None,
    })
}

/// Instantiates a component asynchronously (AU v3; out of process when
/// `out_of_process`) and waits up to `timeout` for it.
pub(crate) fn instantiate_async(
    c: Component,
    out_of_process: bool,
    timeout: Duration,
) -> Result<Unit, String> {
    let (tx, rx) = channel::<(usize, i32)>();
    // The completion may arrive after the wait gave up: it then owns the
    // instance and disposes it. The flag and the send happen under one lock,
    // so an instance is either received below or disposed, never lost.
    let state = Arc::new(Mutex::new(Completion {
        tx: Some(tx),
        abandoned: false,
    }));
    let completion = Arc::clone(&state);
    let done = RcBlock::new(move |unit: AudioUnit, status: i32| {
        let mut g = completion.lock().unwrap_or_else(PoisonError::into_inner);
        if g.abandoned {
            if !unit.is_null() {
                // SAFETY: the instance was just created for this request,
                // which was abandoned: nothing else refers to it.
                unsafe { AudioComponentInstanceDispose(unit) };
            }
            return;
        }
        if let Some(tx) = g.tx.take() {
            let _ = tx.send((unit as usize, status));
        }
    });
    let opts = if out_of_process {
        AudioComponentInstantiationOptions::LoadOutOfProcess
    } else {
        AudioComponentInstantiationOptions::LoadInProcess
    };
    // SAFETY: `c` is valid; the block is retained by the system until it is
    // called.
    unsafe { AudioComponentInstantiate(c.0, opts, &done) };
    let (unit, status) = match rx.recv_timeout(timeout) {
        Ok(v) => v,
        Err(_) => {
            let mut g = state.lock().unwrap_or_else(PoisonError::into_inner);
            g.abandoned = true;
            // It may have been sent between the timeout and the lock.
            rx.try_recv()
                .map_err(|_| "instantiation timed out".to_string())?
        }
    };
    if unit == 0 {
        os("AudioComponentInstantiate", status)?;
        return Err("AudioComponentInstantiate gave no instance".into());
    }
    if let Err(e) = os("AudioComponentInstantiate", status) {
        // SAFETY: an instance came with an error status; it is ours and
        // unused.
        unsafe { AudioComponentInstanceDispose(unit as AudioUnit) };
        return Err(e);
    }
    Ok(Unit {
        unit: unit as AudioUnit,
        notices: None,
    })
}

/// What the v3 completion handler shares with the waiting loader.
struct Completion {
    tx: Option<Sender<(usize, i32)>>,
    abandoned: bool,
}

fn stream(sample_rate: f64, channels: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: sample_rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat
            | kAudioFormatFlagIsPacked
            | kAudioFormatFlagIsNonInterleaved,
        mBytesPerPacket: 4,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

impl Unit {
    fn get<T: Copy>(
        &self,
        id: AudioUnitPropertyID,
        scope: AudioUnitScope,
        element: u32,
        zero: T,
    ) -> Option<T> {
        let mut v = zero;
        let mut size = size_of::<T>() as u32;
        // SAFETY: `v` has room for `size` bytes of the property's type, which
        // the caller names with `T`.
        let st = unsafe {
            AudioUnitGetProperty(
                self.unit,
                id,
                scope,
                element,
                NonNull::from(&mut v).cast::<c_void>(),
                NonNull::from(&mut size),
            )
        };
        (st == 0).then_some(v)
    }

    fn set<T>(
        &self,
        call: &str,
        id: AudioUnitPropertyID,
        scope: AudioUnitScope,
        element: u32,
        v: &T,
    ) -> Result<(), String> {
        os(call, self.set_status(id, scope, element, v))
    }

    /// [`Unit::set`] with the unit's own `OSStatus` (0 on success).
    fn set_status<T>(
        &self,
        id: AudioUnitPropertyID,
        scope: AudioUnitScope,
        element: u32,
        v: &T,
    ) -> i32 {
        // SAFETY: `v` outlives the call and its size matches the property's
        // type (named by the caller).
        unsafe {
            AudioUnitSetProperty(
                self.unit,
                id,
                scope,
                element,
                (v as *const T).cast::<c_void>(),
                size_of::<T>() as u32,
            )
        }
    }

    /// Buses in `scope` (input or output).
    pub(crate) fn element_count(&self, scope: AudioUnitScope) -> u32 {
        self.get(kAudioUnitProperty_ElementCount, scope, 0, 0u32)
            .unwrap_or(0)
    }

    /// Asks for `count` buses in `scope`; false when the unit refuses.
    pub(crate) fn set_element_count(&self, scope: AudioUnitScope, count: u32) -> bool {
        self.set(
            "AudioUnitSetProperty(ElementCount)",
            kAudioUnitProperty_ElementCount,
            scope,
            0,
            &count,
        )
        .is_ok()
    }

    /// Channels of bus `element` in `scope`, as the unit has it now.
    pub(crate) fn channels(&self, scope: AudioUnitScope, element: u32) -> u32 {
        self.get(
            kAudioUnitProperty_StreamFormat,
            scope,
            element,
            stream(0.0, 0),
        )
        .map_or(0, |f| f.mChannelsPerFrame)
    }

    /// Sets bus `element` of `scope` to non-interleaved f32.
    pub(crate) fn set_format(
        &self,
        scope: AudioUnitScope,
        element: u32,
        sample_rate: f64,
        channels: u32,
    ) -> Result<(), String> {
        self.set(
            "AudioUnitSetProperty(StreamFormat)",
            kAudioUnitProperty_StreamFormat,
            scope,
            element,
            &stream(sample_rate, channels),
        )
    }

    /// Largest block it will be asked for.
    pub(crate) fn set_max_frames(&self, frames: u32) -> Result<(), String> {
        self.set(
            "AudioUnitSetProperty(MaximumFramesPerSlice)",
            kAudioUnitProperty_MaximumFramesPerSlice,
            kAudioUnitScope_Global,
            0,
            &frames,
        )
    }

    /// Asks the unit to render offline (`on`) or in real time
    /// (`kAudioUnitProperty_OfflineRender`, global scope; plan 5f-2
    /// Ruling 7).
    pub(crate) fn set_offline_render(&self, on: bool) -> OfflineRender {
        offline_answer(self.set_status(
            kAudioUnitProperty_OfflineRender,
            kAudioUnitScope_Global,
            0,
            &u32::from(on),
        ))
    }

    /// (presetNumber, name) of the factory presets; empty when the unit has none.
    pub(crate) fn factory_presets(&self) -> Vec<(i32, String)> {
        let mut array: *const CFArray = ptr::null();
        let mut size = size_of::<*const CFArray>() as u32;
        // SAFETY: `array` receives a +1 CFArrayRef of `*const AUPreset`.
        let st = unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioUnitProperty_FactoryPresets,
                kAudioUnitScope_Global,
                0,
                NonNull::from(&mut array).cast::<c_void>(),
                NonNull::from(&mut size),
            )
        };
        if st != 0 {
            return Vec::new();
        }
        let Some(array) = NonNull::new(array.cast_mut()) else {
            return Vec::new();
        };
        // SAFETY: only the array is ours (+1); its entries and their names
        // belong to it and are read while it is alive (never released here).
        let array = unsafe { CFRetained::from_raw(array) };
        let n = array.count().max(0);
        let mut out = Vec::new();
        for i in 0..n {
            // SAFETY: `i` is in range; the values are `*const AUPreset`.
            let entry = unsafe { array.value_at_index(i) }.cast::<AUPreset>();
            if entry.is_null() {
                continue;
            }
            // SAFETY: a non-null entry of a live array points at an AUPreset.
            let AUPreset {
                presetNumber,
                presetName,
            } = unsafe { *entry };
            let name = if presetName.is_null() {
                String::new()
            } else {
                // SAFETY: a borrowed CFString, valid while the array lives.
                unsafe { &*presetName }.to_string()
            };
            out.push((presetNumber, name));
        }
        out
    }

    /// The present preset's number.
    pub(crate) fn present_preset(&self) -> Option<i32> {
        let zero = AUPreset {
            presetNumber: 0,
            presetName: ptr::null(),
        };
        let p = self.get(
            kAudioUnitProperty_PresentPreset,
            kAudioUnitScope_Global,
            0,
            zero,
        )?;
        // The name came back +1: released here.
        drop(cfstring(p.presetName));
        Some(p.presetNumber)
    }

    /// Makes `number`/`name` the present preset.
    pub(crate) fn set_present_preset(&self, number: i32, name: &str) -> Result<(), String> {
        let name = CFString::from_str(name);
        let preset = AUPreset {
            presetNumber: number,
            presetName: CFRetained::as_ptr(&name).as_ptr().cast_const(),
        };
        // The name is borrowed for the call; the unit copies what it keeps.
        self.set(
            "AudioUnitSetProperty(PresentPreset)",
            kAudioUnitProperty_PresentPreset,
            kAudioUnitScope_Global,
            0,
            &preset,
        )
    }

    /// Feeds input bus `element` from `callback` with `refcon`.
    pub(crate) fn set_input(&self, element: u32, refcon: *mut c_void) -> Result<(), String> {
        let cb = AURenderCallbackStruct {
            inputProc: Some(render_input),
            inputProcRefCon: refcon,
        };
        self.set(
            "AudioUnitSetProperty(SetRenderCallback)",
            kAudioUnitProperty_SetRenderCallback,
            objc2_audio_toolbox::kAudioUnitScope_Input,
            element,
            &cb,
        )
    }

    /// Allocates for rendering (activation).
    pub(crate) fn initialize(&self) -> Result<(), String> {
        // SAFETY: the unit is open and configured.
        os("AudioUnitInitialize", unsafe {
            AudioUnitInitialize(self.unit)
        })
    }

    /// Frees what `initialize` allocated (deactivation).
    pub(crate) fn uninitialize(&self) {
        // SAFETY: the unit is open; uninitializing twice is harmless.
        unsafe { AudioUnitUninitialize(self.unit) };
    }

    /// Clears its DSP state. // RT
    pub(crate) fn reset(&self) {
        // SAFETY: the unit is open. // RT
        unsafe { AudioUnitReset(self.unit, kAudioUnitScope_Global, 0) };
    }

    /// Latency in seconds.
    pub(crate) fn latency(&self) -> f64 {
        self.get(
            kAudioUnitProperty_Latency,
            kAudioUnitScope_Global,
            0,
            0.0f64,
        )
        .unwrap_or(0.0)
    }

    /// Tail in seconds.
    pub(crate) fn tail(&self) -> f64 {
        self.get(
            kAudioUnitProperty_TailTime,
            kAudioUnitScope_Global,
            0,
            0.0f64,
        )
        .unwrap_or(0.0)
    }

    /// Listens for the unit's property notices into `notices`: Latency
    /// (it sets `notices.latency`) and the [`STATE_NOTICES`] (they set
    /// `notices.state`) always; the other [`WATCHED`] properties only while
    /// the plug-in trace is on, so with the trace off nothing else is
    /// added. A property the unit refuses to report is skipped; the error
    /// is Latency's.
    pub(crate) fn watch_properties(&mut self, notices: Arc<Notices>) -> Result<(), String> {
        let refcon = Arc::as_ptr(&notices).cast_mut().cast::<c_void>();
        // Kept before any registration: `refcon` must outlive them all.
        self.notices = Some(notices);
        let add = |id: AudioUnitPropertyID| {
            // SAFETY: `refcon` points at the notices, which `self` keeps
            // alive (`notices`) until the unit is disposed, which removes
            // the listener.
            os("AudioUnitAddPropertyListener", unsafe {
                AudioUnitAddPropertyListener(self.unit, id, Some(property_changed), refcon)
            })
        };
        let latency = add(kAudioUnitProperty_Latency);
        for id in STATE_NOTICES {
            let _ = add(id);
        }
        if core_host::trace::enabled() {
            for (id, _) in WATCHED {
                if id != kAudioUnitProperty_Latency && !STATE_NOTICES.contains(&id) {
                    let _ = add(id);
                }
            }
        }
        latency
    }

    /// Global parameter addresses.
    pub(crate) fn parameter_ids(&self) -> Vec<u32> {
        let mut size = 0u32;
        // SAFETY: `size` is a valid out-pointer; no data pointer is passed.
        let st = unsafe {
            AudioUnitGetPropertyInfo(
                self.unit,
                kAudioUnitProperty_ParameterList,
                kAudioUnitScope_Global,
                0,
                &mut size,
                ptr::null_mut(),
            )
        };
        if st != 0 || size == 0 {
            return Vec::new();
        }
        let mut ids = vec![0u32; size as usize / size_of::<u32>()];
        let mut size = (ids.len() * size_of::<u32>()) as u32;
        // SAFETY: `ids` has room for `size` bytes.
        let st = unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioUnitProperty_ParameterList,
                kAudioUnitScope_Global,
                0,
                NonNull::new_unchecked(ids.as_mut_ptr().cast::<c_void>()),
                NonNull::from(&mut size),
            )
        };
        if st != 0 {
            return Vec::new();
        }
        ids.truncate(size as usize / size_of::<u32>());
        ids
    }

    /// `(name, min, max, default, flags, unit)` of parameter `id`.
    pub(crate) fn parameter_info(
        &self,
        id: u32,
    ) -> Option<(String, f32, f32, f32, AudioUnitParameterOptions, u32)> {
        // SAFETY: the info struct is plain data; all-zero is a valid value.
        let zero: AudioUnitParameterInfo = unsafe { std::mem::zeroed() };
        let info = self.get(
            kAudioUnitProperty_ParameterInfo,
            kAudioUnitScope_Global,
            id,
            zero,
        )?;
        let flags = info.flags;
        let name = if flags.contains(AudioUnitParameterOptions::Flag_HasCFNameString)
            && !info.cfNameString.is_null()
        {
            let s = info.cfNameString;
            if flags.contains(AudioUnitParameterOptions::Flag_CFNameRelease) {
                cfstring(s)
            } else {
                // SAFETY: a non-owned CFString valid while the unit lives.
                unsafe { &*s }.to_string()
            }
        } else {
            let bytes: Vec<u8> = info
                .name
                .iter()
                .take_while(|c| **c != 0)
                .map(|c| *c as u8)
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        if info.unit == AudioUnitParameterUnit::CustomUnit
            && flags.contains(AudioUnitParameterOptions::Flag_CFNameRelease)
        {
            // The host owns the custom unit name too; release it.
            drop(cfstring(info.unitName));
        }
        Some((
            name,
            info.minValue,
            info.maxValue,
            info.defaultValue,
            flags,
            info.unit.0,
        ))
    }

    /// Parameter `id`'s value.
    pub(crate) fn get_param(&self, id: u32) -> Option<f32> {
        let mut v = 0.0f32;
        // SAFETY: `v` is a valid out-pointer.
        let st = unsafe {
            AudioUnitGetParameter(
                self.unit,
                id,
                kAudioUnitScope_Global,
                0,
                NonNull::from(&mut v),
            )
        };
        (st == 0).then_some(v)
    }

    /// Sets parameter `id` at `offset` frames into the next render. // RT
    pub(crate) fn set_param(&self, id: u32, value: f32, offset: u32) {
        // SAFETY: plain values; the unit is open. // RT
        unsafe { AudioUnitSetParameter(self.unit, id, kAudioUnitScope_Global, 0, value, offset) };
    }

    /// Queues a MIDI 1.0 message at `offset` frames into the next render.
    /// // RT
    pub(crate) fn midi(&self, status: u8, d1: u8, d2: u8, offset: u32) {
        // SAFETY: plain values; the unit is open. // RT
        unsafe {
            MusicDeviceMIDIEvent(
                self.unit,
                u32::from(status),
                u32::from(d1),
                u32::from(d2),
                offset,
            )
        };
    }

    /// The unit's state (`ClassInfo`) as a binary property list.
    pub(crate) fn save_state(&self) -> Result<Vec<u8>, String> {
        let mut plist: *const c_void = ptr::null();
        let mut size = size_of::<*const c_void>() as u32;
        // SAFETY: `plist` receives a +1 CFPropertyListRef.
        os("AudioUnitGetProperty(ClassInfo)", unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioUnitProperty_ClassInfo,
                kAudioUnitScope_Global,
                0,
                NonNull::from(&mut plist).cast::<c_void>(),
                NonNull::from(&mut size),
            )
        })?;
        let plist = NonNull::new(plist.cast_mut().cast::<CFPropertyList>())
            .ok_or("the unit returned no state")?;
        // SAFETY: we own the +1 reference returned above.
        let plist = unsafe { CFRetained::from_raw(plist) };
        // SAFETY: `plist` is a valid property list; null error pointer.
        let data = unsafe {
            CFPropertyListCreateData(
                None,
                Some(&plist),
                CFPropertyListFormat::BinaryFormat_v1_0,
                0,
                ptr::null_mut(),
            )
        }
        .ok_or("the state is not a property list")?;
        Ok(data.to_vec())
    }

    /// Restores a state from [`Unit::save_state`].
    /// A binary list (`bplist`, whatever its version byte) is sized by
    /// `plist::written_size` first (final review follow-up): one whose
    /// shared objects would expand past
    /// `plist::MAX_PLIST_BYTES` when the unit reads it is refused unread.
    pub(crate) fn load_state(&self, bytes: &[u8]) -> Result<(), String> {
        // Any version byte: CF reads every `bplist0?` (final re-review N1).
        if bytes.starts_with(b"bplist") {
            let cap = crate::plist::MAX_PLIST_BYTES as u64;
            if crate::plist::written_size(bytes, cap)? > cap {
                return Err("the state would be too large read out".to_owned());
            }
        }
        let data = CFData::from_bytes(bytes);
        // SAFETY: `data` is valid; null format and error pointers.
        let plist = unsafe {
            CFPropertyListCreateWithData(None, Some(&data), 0, ptr::null_mut(), ptr::null_mut())
        }
        .ok_or("not a property list")?;
        let raw: *const CFPropertyList = CFRetained::as_ptr(&plist).as_ptr();
        // SAFETY: the unit copies what it needs from the property list,
        // which outlives the call.
        os("AudioUnitSetProperty(ClassInfo)", unsafe {
            AudioUnitSetProperty(
                self.unit,
                kAudioUnitProperty_ClassInfo,
                kAudioUnitScope_Global,
                0,
                (&raw const raw).cast::<c_void>(),
                size_of::<*const c_void>() as u32,
            )
        })
    }

    /// Renders `frames` frames of output bus `bus` into `channels` (fewer
    /// when a channel is shorter), at `sample_time`. False when the unit
    /// failed.
    /// // RT
    pub(crate) fn render(
        &self,
        bus: u32,
        sample_time: f64,
        frames: u32,
        channels: &mut [Box<[f32]>],
    ) -> bool {
        let n = channels.len().min(MAX_BUS_CHANNELS);
        // Never let the unit write past a channel: render no more frames
        // than the shortest one holds.
        let shortest = channels
            .iter()
            .take(n)
            .map(|c| u32::try_from(c.len()).unwrap_or(u32::MAX))
            .min()
            .unwrap_or(frames);
        let frames = frames.min(shortest);
        let bytes = frames * 4;
        let empty = AudioBuffer {
            mNumberChannels: 1,
            mDataByteSize: 0,
            mData: ptr::null_mut(),
        };
        let mut list = BufferList {
            count: n as u32,
            buffers: [empty; MAX_BUS_CHANNELS],
        };
        for (b, ch) in list.buffers.iter_mut().zip(channels.iter_mut()) {
            b.mDataByteSize = bytes;
            b.mData = ch.as_mut_ptr().cast::<c_void>();
        }
        let mut stamp = timestamp(sample_time);
        let mut flags = AudioUnitRenderActionFlags(0);
        // SAFETY: `list` describes `n` buffers of `frames` f32 owned by
        // `channels` (each at least `frames` long, clamped above), valid for
        // the call; `stamp` and `flags` are valid. //
        // RT
        let st = unsafe {
            AudioUnitRender(
                self.unit,
                &mut flags,
                NonNull::from(&mut stamp),
                bus,
                frames,
                NonNull::from(&mut list).cast::<AudioBufferList>(),
            )
        };
        if st != 0 {
            return false;
        }
        // If the unit substituted its own buffers, copy from them.
        for (b, ch) in list.buffers.iter().zip(channels.iter_mut()) {
            let ours = ch.as_mut_ptr().cast::<c_void>();
            if b.mData != ours && !b.mData.is_null() {
                // SAFETY: the unit guarantees `mData` holds `frames` samples
                // until its next render. // RT
                let src =
                    unsafe { std::slice::from_raw_parts(b.mData.cast::<f32>(), frames as usize) };
                if let Some(d) = ch.get_mut(..frames as usize) {
                    d.copy_from_slice(src);
                }
            }
        }
        true
    }
}

/// An `AudioBufferList` with room for [`MAX_BUS_CHANNELS`] buffers.
#[repr(C)]
struct BufferList {
    count: u32,
    buffers: [AudioBuffer; MAX_BUS_CHANNELS],
}

fn timestamp(sample_time: f64) -> AudioTimeStamp {
    AudioTimeStamp {
        mSampleTime: sample_time,
        mHostTime: 0,
        mRateScalar: 0.0,
        mWordClockTime: 0,
        mSMPTETime: SMPTETime {
            mSubframes: 0,
            mSubframeDivisor: 0,
            mCounter: 0,
            mType: SMPTETimeType(0),
            mFlags: SMPTETimeFlags(0),
            mHours: 0,
            mMinutes: 0,
            mSeconds: 0,
            mFrames: 0,
        },
        mFlags: AudioTimeStampFlags::SampleTimeValid,
        mReserved: 0,
    }
}

/// Where the input callback reads from: set by the processor before each
/// render. Bus 0 is the main input, bus 1 the sidechain.
#[derive(Debug)]
struct InputFeed {
    /// `(pointer, channels)` per bus; null means silence.
    buses: [(*mut Box<[f32]>, usize); 2],
    /// Frames available in each channel.
    frames: usize,
    /// Silence, for buses with nothing routed (at least `frames` long).
    zeros: Box<[f32]>,
}

/// Owns an [`InputFeed`] on the heap. The unit's input callbacks get its
/// raw address (`refcon`) and only ever go through that pointer, so moving
/// the handle or writing through it never invalidates what they hold.
#[derive(Debug)]
pub(crate) struct Feed(NonNull<InputFeed>);

// SAFETY: the feed is touched by its owner (the processor) and by the render
// callback inside the owner's `AudioUnitRender` call: one thread at a time.
unsafe impl Send for Feed {}

impl Feed {
    /// A feed with silence for blocks of up to `max_frames`.
    pub(crate) fn new(max_frames: u32) -> Feed {
        let feed = Box::new(InputFeed {
            buses: [(ptr::null_mut(), 0); 2],
            frames: 0,
            zeros: vec![0.0; max_frames as usize].into_boxed_slice(),
        });
        Feed(NonNull::from(Box::leak(feed)))
    }

    /// The callbacks' `refcon`.
    pub(crate) fn refcon(&self) -> *mut c_void {
        self.0.as_ptr().cast::<c_void>()
    }

    /// Points the callbacks at `buses` (`(channels, count)` for the main
    /// input and the sidechain), `frames` long; null for silence. // RT
    pub(crate) fn set(&mut self, buses: [(*mut Box<[f32]>, usize); 2], frames: usize) {
        let p = self.0.as_ptr();
        // SAFETY: the feed is alive (owned by `self`) and no callback runs
        // now: they run only inside `AudioUnitRender`, which the owner is
        // not in while it holds `&mut self`. // RT
        unsafe {
            (*p).buses = buses;
            (*p).frames = frames;
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `Box::leak` in `new` and is freed
        // once, here; the unit is not rendered any more (its processor is
        // being dropped).
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

/// The AudioUnit input callback: hands the unit our input channels (when
/// its buffers are null) or copies them into its buffers. // RT
unsafe extern "C-unwind" fn render_input(
    refcon: NonNull<c_void>,
    _flags: NonNull<AudioUnitRenderActionFlags>,
    _stamp: NonNull<AudioTimeStamp>,
    bus: u32,
    frames: u32,
    io_data: *mut AudioBufferList,
) -> i32 {
    let feed = refcon.cast::<InputFeed>().as_ptr();
    // SAFETY: `refcon` is the processor's live `InputFeed` (see `Feed`),
    // not written while the processor is inside `AudioUnitRender`; only
    // plain fields are read, through the raw pointer.
    let (buses, avail, zeros, zeros_len) = unsafe {
        let z: &mut Box<[f32]> = &mut (*feed).zeros;
        ((*feed).buses, (*feed).frames, z.as_mut_ptr(), z.len())
    };
    let Some(list) = NonNull::new(io_data) else {
        return 0;
    };
    // SAFETY: the unit passes a valid list with `mNumberBuffers` buffers.
    let count = unsafe { (*list.as_ptr()).mNumberBuffers } as usize;
    // SAFETY: the buffers trail the header, `count` of them.
    let buffers = unsafe {
        std::slice::from_raw_parts_mut(
            (&raw mut (*list.as_ptr()).mBuffers).cast::<AudioBuffer>(),
            count,
        )
    };
    let (src, channels) = buses
        .get(bus as usize)
        .copied()
        .unwrap_or((ptr::null_mut(), 0));
    let n = (frames as usize).min(avail);
    for (k, b) in buffers.iter_mut().enumerate() {
        // A mono source feeds every channel; nothing routed is silence.
        // Either way several of the unit's buffers may be lent the same
        // memory: that is fine because a unit only reads input it was lent
        // (the AUBase contract when it passes null buffers).
        let chan: Option<&mut [f32]> = if src.is_null() || channels == 0 {
            None
        } else {
            // SAFETY: `src` points at `channels` boxed channels owned by the
            // processor's context, valid and unaliased during the render;
            // the reference ends with this iteration.
            Some(unsafe { &mut **src.add(k.min(channels - 1)) })
        };
        if b.mData.is_null() {
            // The unit wants our buffer: lend it the channel (or silence).
            let (data, len) = match chan {
                Some(c) => (c.as_mut_ptr(), c.len()),
                None => (zeros, zeros_len),
            };
            b.mData = data.cast::<c_void>();
            b.mDataByteSize = (n.min(len) * 4) as u32;
            continue;
        }
        let want = (frames as usize).min(b.mDataByteSize as usize / 4);
        // SAFETY: the unit's buffer holds `mDataByteSize` bytes. // RT
        let dst = unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), want) };
        let src_samples = chan.and_then(|c| c.get(..n.min(want)));
        let copied = match src_samples {
            Some(s) => {
                if let Some(d) = dst.get_mut(..s.len()) {
                    d.copy_from_slice(s);
                }
                s.len()
            }
            None => 0,
        };
        if let Some(rest) = dst.get_mut(copied..) {
            rest.fill(0.0);
        }
    }
    0
}

unsafe extern "C" {
    /// Non-zero on the process's main thread. Reads the calling thread's
    /// own flag: no lock, no allocation (real-time safe).
    fn pthread_main_np() -> std::ffi::c_int;
}

/// The property listener for every [`WATCHED`] property. // any thread
///
/// AudioToolbox may call it on the audio thread (LastRenderError is posted
/// from render, and a unit may post others there), so it must stay
/// real-time safe up to the main-thread check: before that check it only
/// sets the latency, state or preset flag and finds the property in fixed
/// tables.
/// Off the main thread it never traces: it bumps the property's atomic
/// count (only while the trace is on), and `AuInstance::idle` traces the
/// count later on the main thread. No formatting, allocation, lock or file I/O
/// happens before the check, and none at all off the main thread.
unsafe extern "C-unwind" fn property_changed(
    refcon: NonNull<c_void>,
    _unit: AudioUnit,
    id: AudioUnitPropertyID,
    scope: AudioUnitScope,
    element: u32,
) {
    // SAFETY: `refcon` is the `Notices` the unit keeps alive while it is
    // registered.
    let notices = unsafe { refcon.cast::<Notices>().as_ref() };
    if id == kAudioUnitProperty_Latency {
        notices.latency.store(true, Ordering::Release);
    }
    if STATE_NOTICES.contains(&id) {
        notices.state.store(true, Ordering::Release);
    }
    if id == kAudioUnitProperty_PresentPreset || id == kAudioUnitProperty_CurrentPreset {
        notices.preset.store(true, Ordering::Release);
    }
    let Some(i) = WATCHED.iter().position(|(p, _)| *p == id) else {
        return;
    };
    // SAFETY: no arguments; reads the calling thread's flag.
    if unsafe { pthread_main_np() } == 0 {
        if core_host::trace::enabled() {
            if let Some(c) = notices.counts.get(i) {
                c.fetch_add(1, Ordering::Relaxed);
            }
        }
        return;
    }
    // The main thread from here on: tracing is allowed.
    let name = WATCHED.get(i).map_or("", |w| w.1);
    core_host::plugin_trace!(
        "au",
        "slot={} notice property={name} scope={scope} element={element}",
        notices.slot()
    );
}

/// `AudioUnitEvent` (not in the generated bindings: it holds a union).
#[repr(C)]
#[derive(Clone, Copy)]
struct AudioUnitEvent {
    event_type: AudioUnitEventType,
    argument: AudioUnitParameter,
}

type ListenerBlock = block2::DynBlock<dyn Fn(*mut c_void, *const c_void, u64, f32)>;

unsafe extern "C-unwind" {
    fn AUEventListenerCreateWithDispatchQueue(
        out_listener: *mut AUParameterListenerRef,
        notification_interval: f32,
        value_change_granularity: f32,
        queue: *mut c_void,
        block: &ListenerBlock,
    ) -> i32;
    fn AUEventListenerAddEventType(
        listener: AUParameterListenerRef,
        object: *mut c_void,
        event: *const AudioUnitEvent,
    ) -> i32;
    fn AUEventListenerNotify(
        listener: AUParameterListenerRef,
        object: *mut c_void,
        event: *const AudioUnitEvent,
    ) -> i32;
    fn dispatch_queue_create(label: *const std::ffi::c_char, attr: *mut c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
}

/// A UI parameter event: `(kind, parameter, value)` with kind 0 = value,
/// 1 = begin gesture, 2 = end gesture.
pub(crate) type UiEvent = (u32, u32, f32);

/// Listens for parameter changes and gestures made in the plugin's own UI.
pub(crate) struct GestureListener {
    listener: AUParameterListenerRef,
    /// A serial queue, so events arrive in order.
    queue: *mut c_void,
    events: Arc<Mutex<Vec<UiEvent>>>,
}

// SAFETY: the listener reference is used only by its owner; the callback
// side touches only the `Mutex`.
unsafe impl Send for GestureListener {}

impl GestureListener {
    /// Listens to every parameter in `ids` of `unit`; the trace names the
    /// unit by `notices`' slot.
    pub(crate) fn new(
        unit: &Unit,
        ids: &[u32],
        notices: Arc<Notices>,
    ) -> Result<GestureListener, String> {
        let events: Arc<Mutex<Vec<UiEvent>>> = Arc::default();
        let sink = Arc::clone(&events);
        // Runs on `queue` below (a private serial dispatch queue), never on
        // the audio thread: it may lock and trace.
        let block = RcBlock::new(
            move |_obj: *mut c_void, ev: *const c_void, _t: u64, value: f32| {
                // SAFETY: the system passes a valid `AudioUnitEvent` for the
                // call (or null, ignored).
                let Some(ev) = (unsafe { ev.cast::<AudioUnitEvent>().as_ref() }) else {
                    return;
                };
                // Traced before the event reaches the sink, so a reader that
                // saw the event finds its line (pre-flight F11).
                core_host::plugin_trace!(
                    "au",
                    "slot={} notice param id={} value={value} kind={}",
                    notices.slot(),
                    ev.argument.mParameterID,
                    match ev.event_type {
                        AudioUnitEventType::ParameterValueChange => "value",
                        AudioUnitEventType::BeginParameterChangeGesture => "begin",
                        AudioUnitEventType::EndParameterChangeGesture => "end",
                        _ => "other",
                    }
                );
                if let Ok(mut v) = sink.lock() {
                    v.push((ev.event_type.0, ev.argument.mParameterID, value));
                }
            },
        );
        let mut listener: AUParameterListenerRef = ptr::null_mut();
        // SAFETY: a static label; null attributes make a serial queue.
        let queue =
            unsafe { dispatch_queue_create(c"org.vizdaw.au-gestures".as_ptr(), ptr::null_mut()) };
        // SAFETY: valid out-pointer and queue; the block is retained by the
        // listener.
        let st = unsafe {
            AUEventListenerCreateWithDispatchQueue(&mut listener, 0.0, 0.0, queue, &block)
        };
        if st != 0 {
            // SAFETY: the queue was created above and is not used.
            unsafe { dispatch_release(queue) };
            return Err(format!(
                "AUEventListenerCreateWithDispatchQueue failed with status {st}"
            ));
        }
        let me = GestureListener {
            listener,
            queue,
            events,
        };
        for &id in ids {
            for kind in [
                AudioUnitEventType::ParameterValueChange,
                AudioUnitEventType::BeginParameterChangeGesture,
                AudioUnitEventType::EndParameterChangeGesture,
            ] {
                let ev = event(unit, kind, id);
                // SAFETY: `ev` is valid for the call; the listener is open.
                unsafe { AUEventListenerAddEventType(me.listener, ptr::null_mut(), &ev) };
            }
        }
        Ok(me)
    }

    /// Events since the last call, in arrival order.
    pub(crate) fn take(&self) -> Vec<UiEvent> {
        self.events
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default()
    }
}

impl Drop for GestureListener {
    fn drop(&mut self) {
        // SAFETY: the listener and queue were created by `new` and are
        // released once, the listener first.
        unsafe {
            AUListenerDispose(self.listener);
            dispatch_release(self.queue);
        }
    }
}

fn event(unit: &Unit, kind: AudioUnitEventType, id: u32) -> AudioUnitEvent {
    AudioUnitEvent {
        event_type: kind,
        argument: AudioUnitParameter {
            mAudioUnit: unit.unit,
            mParameterID: id,
            mScope: kAudioUnitScope_Global,
            mElement: 0,
        },
    }
}

/// Does what a plugin's own UI does when the user drags a control: begin
/// gesture, set the value (notifying listeners), end gesture. Tests use it
/// to stand in for a user.
pub(crate) fn ui_gesture(unit: &Unit, id: u32, value: f32) {
    let begin = event(unit, AudioUnitEventType::BeginParameterChangeGesture, id);
    let end = event(unit, AudioUnitEventType::EndParameterChangeGesture, id);
    let mut param = begin.argument;
    // SAFETY: the events and parameter are valid for each call; a null
    // sending listener notifies every listener.
    unsafe {
        AUEventListenerNotify(ptr::null_mut(), ptr::null_mut(), &begin);
        AUParameterSet(
            ptr::null_mut(),
            ptr::null_mut(),
            NonNull::from(&mut param),
            value,
            0,
        );
        AUEventListenerNotify(ptr::null_mut(), ptr::null_mut(), &end);
    }
}

// ---------------------------------------------------------------------------
// Transport for AUs (`kAudioUnitProperty_HostCallbacks`, spec §5): the
// processor stores each block's facts in atomics before rendering; the
// unit's calls read them on the render thread. // RT

/// The transport facts one unit's host callbacks report.
#[derive(Debug, Default)]
pub(crate) struct HostTransport {
    /// Quarter-note position (f64 bits).
    beat: AtomicU64,
    /// Tempo in BPM (f64 bits).
    tempo: AtomicU64,
    /// Schedule frame (f64 bits).
    sample: AtomicU64,
    /// Stream rate (f64 bits).
    rate: AtomicU64,
    playing: AtomicBool,
    /// Set when playing toggled or the position jumped; cleared when a
    /// unit reads it.
    changed: AtomicBool,
}

impl HostTransport {
    /// A transport at 120 BPM, stopped at 0, for `rate`.
    pub(crate) fn new(rate: f64) -> HostTransport {
        let t = HostTransport::default();
        t.tempo.store(120f64.to_bits(), Ordering::Relaxed);
        t.rate.store(rate.to_bits(), Ordering::Relaxed);
        t
    }

    /// The stream rate changed (activation). Main thread.
    pub(crate) fn set_rate(&self, rate: f64) {
        self.rate.store(rate.to_bits(), Ordering::Relaxed);
    }

    /// Stores one block's facts (`expected` is the frame the previous
    /// block's end predicted: anything else is a jump). // RT
    pub(crate) fn set(&self, playing: bool, frame: u64, beats: f64, tempo: f64, expected: u64) {
        let was = self.playing.swap(playing, Ordering::Relaxed);
        if was != playing || frame != expected {
            self.changed.store(true, Ordering::Relaxed);
        }
        self.beat.store(beats.to_bits(), Ordering::Relaxed);
        let tempo = if tempo.is_finite() && tempo > 0.0 {
            tempo
        } else {
            120.0
        };
        self.tempo.store(tempo.to_bits(), Ordering::Relaxed);
        self.sample
            .store((frame as f64).to_bits(), Ordering::Relaxed);
    }

    fn f(a: &AtomicU64) -> f64 {
        f64::from_bits(a.load(Ordering::Relaxed))
    }

    /// What `beatAndTempoProc` reports: beat, tempo. // RT
    pub(crate) fn beat_and_tempo(&self) -> (f64, f64) {
        (Self::f(&self.beat), Self::f(&self.tempo))
    }

    /// What `musicalTimeLocationProc` reports: frames to the next whole
    /// beat, the 4/4 time signature (3b Plan Ruling 11) and the downbeat of
    /// the current bar. // RT
    pub(crate) fn musical_time(&self) -> (u32, f32, u32, f64) {
        let beat = Self::f(&self.beat);
        let frames_per_beat = 60.0 / Self::f(&self.tempo) * Self::f(&self.rate);
        let to_next = (beat.ceil() - beat) * frames_per_beat;
        let downbeat = (beat / 4.0).floor() * 4.0;
        (to_next.round().max(0.0) as u32, 4.0, 4, downbeat)
    }

    /// What `transportStateProc2` reports: playing, changed (cleared by the
    /// read), sample position. // RT
    pub(crate) fn state(&self) -> (bool, bool, f64) {
        (
            self.playing.load(Ordering::Relaxed),
            self.changed.swap(false, Ordering::Relaxed),
            Self::f(&self.sample),
        )
    }
}

/// `refcon` is the `HostTransport` the callbacks were installed with.
unsafe fn transport<'a>(refcon: *mut c_void) -> Option<&'a HostTransport> {
    // SAFETY: the callbacks are installed with a pointer to a
    // `HostTransport` that the instance and its processor keep alive (in an
    // `Arc`) for as long as the unit exists.
    unsafe { refcon.cast::<HostTransport>().as_ref() }
}

unsafe extern "C-unwind" fn beat_and_tempo_proc(
    refcon: *mut c_void,
    beat: *mut f64,
    tempo: *mut f64,
) -> i32 {
    // SAFETY: see `transport`.
    let Some(t) = (unsafe { transport(refcon) }) else {
        return -10863; // kAudioUnitErr_CannotDoInCurrentContext
    };
    let (b, bpm) = t.beat_and_tempo();
    // SAFETY: the unit passes valid out-pointers or null for values it
    // does not want.
    unsafe {
        if let Some(p) = beat.as_mut() {
            *p = b;
        }
        if let Some(p) = tempo.as_mut() {
            *p = bpm;
        }
    }
    0
}

unsafe extern "C-unwind" fn musical_time_proc(
    refcon: *mut c_void,
    to_next_beat: *mut u32,
    numerator: *mut f32,
    denominator: *mut u32,
    downbeat: *mut f64,
) -> i32 {
    // SAFETY: see `transport`.
    let Some(t) = (unsafe { transport(refcon) }) else {
        return -10863;
    };
    let (next, num, den, down) = t.musical_time();
    // SAFETY: valid out-pointers or null, as above.
    unsafe {
        if let Some(p) = to_next_beat.as_mut() {
            *p = next;
        }
        if let Some(p) = numerator.as_mut() {
            *p = num;
        }
        if let Some(p) = denominator.as_mut() {
            *p = den;
        }
        if let Some(p) = downbeat.as_mut() {
            *p = down;
        }
    }
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C-unwind" fn transport_state_proc2(
    refcon: *mut c_void,
    playing: *mut u8,
    recording: *mut u8,
    changed: *mut u8,
    sample: *mut f64,
    cycling: *mut u8,
    cycle_start: *mut f64,
    cycle_end: *mut f64,
) -> i32 {
    // SAFETY: see `transport`.
    let Some(t) = (unsafe { transport(refcon) }) else {
        return -10863;
    };
    let (play, moved, at) = t.state();
    // SAFETY: valid out-pointers or null, as above.
    unsafe {
        if let Some(p) = playing.as_mut() {
            *p = u8::from(play);
        }
        if let Some(p) = recording.as_mut() {
            *p = 0;
        }
        if let Some(p) = changed.as_mut() {
            *p = u8::from(moved);
        }
        if let Some(p) = sample.as_mut() {
            *p = at;
        }
        if let Some(p) = cycling.as_mut() {
            *p = 0;
        }
        if let Some(p) = cycle_start.as_mut() {
            *p = 0.0;
        }
        if let Some(p) = cycle_end.as_mut() {
            *p = 0.0;
        }
    }
    0
}

unsafe extern "C-unwind" fn transport_state_proc(
    refcon: *mut c_void,
    playing: *mut u8,
    changed: *mut u8,
    sample: *mut f64,
    cycling: *mut u8,
    cycle_start: *mut f64,
    cycle_end: *mut f64,
) -> i32 {
    // SAFETY: forwards the same pointers (recording not asked).
    unsafe {
        transport_state_proc2(
            refcon,
            playing,
            ptr::null_mut(),
            changed,
            sample,
            cycling,
            cycle_start,
            cycle_end,
        )
    }
}

fn callbacks(t: &HostTransport) -> HostCallbackInfo {
    HostCallbackInfo {
        hostUserData: ptr::from_ref(t).cast_mut().cast::<c_void>(),
        beatAndTempoProc: Some(beat_and_tempo_proc),
        musicalTimeLocationProc: Some(musical_time_proc),
        transportStateProc: Some(transport_state_proc),
        transportStateProc2: Some(transport_state_proc2),
    }
}

impl Unit {
    /// Installs the host callbacks reading `t` (which must outlive the
    /// unit: callers keep it in the same `Arc`s as the unit).
    pub(crate) fn set_host_callbacks(&self, t: &Arc<HostTransport>) -> Result<(), String> {
        let info = callbacks(t);
        self.set(
            "set HostCallbacks",
            kAudioUnitProperty_HostCallbacks,
            kAudioUnitScope_Global,
            0,
            &info,
        )
    }
}

/// What the callbacks installed for `t` report, called the way a unit
/// calls them (tests): beat and tempo; frames to the next beat, numerator,
/// denominator, downbeat; playing, changed, sample.
#[allow(clippy::type_complexity)]
pub(crate) fn call_host_callbacks(
    t: &HostTransport,
) -> ((f64, f64), (u32, f32, u32, f64), (bool, bool, f64)) {
    let info = callbacks(t);
    let (mut b, mut bpm) = (0.0, 0.0);
    let (mut next, mut num, mut den, mut down) = (0u32, 0f32, 0u32, 0.0);
    let (mut play, mut rec, mut moved, mut at, mut cyc, mut cs, mut ce) =
        (0u8, 0u8, 0u8, 0.0, 0u8, 0.0, 0.0);
    // SAFETY: the callbacks get the pointer they were made for and valid
    // out-pointers, exactly as a unit would pass them.
    unsafe {
        if let Some(f) = info.beatAndTempoProc {
            f(info.hostUserData, &mut b, &mut bpm);
        }
        if let Some(f) = info.musicalTimeLocationProc {
            f(info.hostUserData, &mut next, &mut num, &mut den, &mut down);
        }
        if let Some(f) = info.transportStateProc2 {
            f(
                info.hostUserData,
                &mut play,
                &mut rec,
                &mut moved,
                &mut at,
                &mut cyc,
                &mut cs,
                &mut ce,
            );
        }
    }
    (
        (b, bpm),
        (next, num, den, down),
        (play != 0, moved != 0, at),
    )
}

// ---------------------------------------------------------------------------
// Editors (spec §9; 3b Plan Ruling 7 left them to 3c): the unit's own Cocoa
// view (AU v2, `kAudioUnitProperty_CocoaUI`), its view controller's view
// (AU v3, `kAudioUnitProperty_RequestViewController`), or CoreAudioKit's
// generic view. AppKit: main thread only.

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
#[link(name = "CoreAudioKit", kind = "framework")]
unsafe extern "C" {}

/// Where an editor's view came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewKind {
    /// The unit's Cocoa view factory (AU v2).
    Cocoa,
    /// The unit's view controller (AU v3).
    Controller,
    /// CoreAudioKit's `AUGenericView` (a unit without a UI of its own).
    Generic,
}

/// A plugin's `NSView`, shown inside a parent view the app owns. Removed
/// from its parent on drop (before the unit can go: `AuInstance` drops its
/// editor first).
pub(crate) struct View {
    view: Retained<AnyObject>,
    /// A v3 view controller owns its view: kept while the view is shown.
    _controller: Option<Retained<AnyObject>>,
    pub(crate) kind: ViewKind,
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("View").field("kind", &self.kind).finish()
    }
}

/// The size an editor is asked for when the unit has no preference.
const PREFERRED: CGSize = CGSize {
    width: 400.0,
    height: 300.0,
};

/// How an editor view starts: at once (Cocoa, generic) or once an AU v3's
/// view controller arrives.
pub(crate) enum ViewStart {
    /// The view, ready to attach.
    Now(View),
    /// The view controller was requested; poll with
    /// [`Unit::finish_editor_view`].
    Requested(ViewRequest),
}

/// What an asynchronous view-controller request has heard so far (main
/// thread and the unit's completion, under a lock).
#[derive(Debug, Default)]
pub(crate) struct Reply {
    /// The completion ran (with a controller or with nil).
    answered: bool,
    /// A retained controller (`Retained::into_raw`), if given and not yet
    /// taken.
    vc: Option<usize>,
    /// The host stopped waiting: a late controller is not kept.
    abandoned: bool,
}

/// Where a request stands.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Poll {
    /// No answer yet, and still in time.
    Waiting,
    /// Answered: the retained controller (taken out of the reply), or
    /// `None` for a nil answer.
    Answered(Option<usize>),
    /// No answer in time: abandoned (a late one is dropped).
    TimedOut,
}

impl Reply {
    /// The completion's answer (any thread). A controller is kept only
    /// while the host still waits; the return says whether it was.
    pub(crate) fn answer(&mut self, vc: Option<usize>) -> bool {
        self.answered = true;
        if self.abandoned {
            return false;
        }
        self.vc = vc;
        true
    }

    /// Where the request stands at `now`, waiting until `until`.
    pub(crate) fn poll(&mut self, now: Instant, until: Instant) -> Poll {
        if self.answered {
            return Poll::Answered(self.vc.take());
        }
        if now >= until {
            self.abandoned = true;
            return Poll::TimedOut;
        }
        Poll::Waiting
    }

    /// Stops waiting; hands back a controller delivered but not taken.
    pub(crate) fn abandon(&mut self) -> Option<usize> {
        self.abandoned = true;
        self.vc.take()
    }
}

/// An AU v3 view-controller request in flight
/// (`kAudioUnitProperty_RequestViewController`): its completion fills the
/// reply from the main queue (or any thread); nothing waits for it. Dropped
/// (main thread), it abandons the request and releases a controller that
/// came but was never taken.
///
/// It holds a reference to the completion block for as long as it lives
/// (final review M3): a unit that keeps the block without copying it (an
/// ABI breach, but a crash if it happens) still calls a live block, since
/// the request lives until the completion ran or the host gave up.
pub(crate) struct ViewRequest {
    reply: Arc<Mutex<Reply>>,
    until: Instant,
    _completion: RcBlock<dyn Fn(*mut AnyObject)>,
}

impl std::fmt::Debug for ViewRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewRequest")
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

impl ViewRequest {
    fn new(
        reply: Arc<Mutex<Reply>>,
        until: Instant,
        completion: RcBlock<dyn Fn(*mut AnyObject)>,
    ) -> ViewRequest {
        ViewRequest {
            reply,
            until,
            _completion: completion,
        }
    }

    fn poll(&self) -> Poll {
        self.reply
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .poll(Instant::now(), self.until)
    }
}

impl Drop for ViewRequest {
    fn drop(&mut self) {
        let left = self
            .reply
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .abandon();
        if let Some(raw) = left {
            // SAFETY: the reference the completion took and nobody adopted.
            drop(unsafe { Retained::from_raw(raw as *mut AnyObject) });
        }
    }
}

impl Unit {
    /// Starts the unit's editor view without waiting: its Cocoa view, else
    /// a request for its v3 view controller (polled with
    /// [`Unit::finish_editor_view`], given up after `wait`), else the
    /// generic view. Never runs the main run loop (a nested loop would run
    /// the app's main-queue work inside the plug-in call). Main thread
    /// only.
    pub(crate) fn start_editor_view(&self, wait: Duration) -> Result<ViewStart, String> {
        if MainThreadMarker::new().is_none() {
            return Err("plugin editors open on the main thread only".into());
        }
        if let Ok(v) = self.cocoa_view() {
            return Ok(ViewStart::Now(v));
        }
        match self.request_view_controller(wait) {
            Ok(r) => Ok(ViewStart::Requested(r)),
            Err(_) => self.generic_view().map(ViewStart::Now),
        }
    }

    /// The view of request `r` once it is answered: the controller's view,
    /// or the generic view when the unit answered nil, gave a controller
    /// without a view, or did not answer in time. `None` while it is still
    /// waiting. Main thread only.
    pub(crate) fn finish_editor_view(&self, r: &ViewRequest) -> Option<Result<View, String>> {
        if MainThreadMarker::new().is_none() {
            return Some(Err("plugin editors open on the main thread only".into()));
        }
        let view = match r.poll() {
            Poll::Waiting => return None,
            Poll::Answered(Some(raw)) => controller_view(raw),
            Poll::Answered(None) | Poll::TimedOut => Err("no view controller".to_string()),
        };
        Some(view.or_else(|_| self.generic_view()))
    }

    fn cocoa_view(&self) -> Result<View, String> {
        let mut size = 0u32;
        // SAFETY: valid unit and out-pointer; no data is written.
        os("CocoaUI info", unsafe {
            AudioUnitGetPropertyInfo(
                self.unit,
                kAudioUnitProperty_CocoaUI,
                kAudioUnitScope_Global,
                0,
                &mut size,
                ptr::null_mut(),
            )
        })?;
        let n = size as usize;
        if n < size_of::<AudioUnitCocoaViewInfo>() {
            return Err("no Cocoa view".into());
        }
        // One URL followed by at least one class name, each a CF object.
        let mut raw = vec![ptr::null::<c_void>(); n.div_ceil(size_of::<*const c_void>())];
        // SAFETY: `raw` has room for `size` bytes.
        os("CocoaUI", unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioUnitProperty_CocoaUI,
                kAudioUnitScope_Global,
                0,
                NonNull::new_unchecked(raw.as_mut_ptr().cast::<c_void>()),
                NonNull::from(&mut size),
            )
        })?;
        // SAFETY: the property hands the host one reference to each CF
        // object (the URL, then every class name); each non-null entry is
        // adopted exactly once here, so every path below releases them.
        let (url, mut names) = unsafe {
            let mut it = raw.iter().take(n / size_of::<*const c_void>());
            let url = it
                .next()
                .and_then(|u| NonNull::new(u.cast_mut().cast::<CFURL>()))
                .map(|u| CFRetained::from_raw(u));
            let names: Vec<CFRetained<CFString>> = it
                .filter_map(|c| NonNull::new(c.cast_mut().cast::<CFString>()))
                .map(|c| CFRetained::from_raw(c))
                .collect();
            (url, names)
        };
        if names.is_empty() {
            return Err("empty Cocoa view info".into());
        }
        let url = url.ok_or("empty Cocoa view info")?;
        let class = names.swap_remove(0);
        let bundle = CFBundle::new(None, Some(&url)).ok_or("cannot open the view bundle")?;
        // SAFETY: loading the plugin's own view bundle runs its
        // initializers; the plugin is trusted in-process code by then.
        if !unsafe { bundle.load_executable() } {
            return Err("cannot load the view bundle".into());
        }
        let name = CString::new(class.to_string()).map_err(|e| e.to_string())?;
        let cls = AnyClass::get(&name).ok_or("no view factory class")?;
        // SAFETY: the class implements `AUCocoaUIBase` (that is what the
        // property names); `new` returns an owned factory and
        // `uiViewForAudioUnit:withSize:` an autoreleased `NSView` for a live
        // unit.
        let view: Option<Retained<AnyObject>> = unsafe {
            let factory: Retained<AnyObject> = msg_send![cls, new];
            msg_send![&factory, uiViewForAudioUnit: self.unit, withSize: PREFERRED]
        };
        Ok(View {
            view: view.ok_or("the view factory made no view")?,
            _controller: None,
            kind: ViewKind::Cocoa,
        })
    }

    /// Asks the unit for its view controller; the completion fills the
    /// request's reply.
    fn request_view_controller(&self, wait: Duration) -> Result<ViewRequest, String> {
        let reply: Arc<Mutex<Reply>> = Arc::new(Mutex::new(Reply::default()));
        let fill = Arc::clone(&reply);
        let block = RcBlock::new(move |vc: *mut AnyObject| {
            let mut r = fill.lock().unwrap_or_else(PoisonError::into_inner);
            // Once the host stopped waiting, a late controller is not
            // touched (the lock keeps the close from racing this).
            let vc = if r.abandoned {
                None
            } else {
                // SAFETY: the unit hands over a valid view controller (or
                // null); one reference is taken here and adopted by
                // `controller_view` or released by `ViewRequest`'s drop.
                unsafe { Retained::retain(vc) }.map(|vc| Retained::into_raw(vc) as usize)
            };
            r.answer(vc);
        });
        let ptr_to_block: *const block2::Block<dyn Fn(*mut AnyObject)> = &*block;
        self.set(
            "RequestViewController",
            kAudioUnitProperty_RequestViewController,
            kAudioUnitScope_Global,
            0,
            &ptr_to_block,
        )?;
        Ok(ViewRequest::new(reply, Instant::now() + wait, block))
    }

    fn generic_view(&self) -> Result<View, String> {
        let cls = AnyClass::get(c"AUGenericView").ok_or("CoreAudioKit is missing")?;
        // SAFETY: `AUGenericView` is an NSView subclass whose
        // `initWithAudioUnit:` takes a live unit.
        let view: Option<Retained<AnyObject>> = unsafe {
            let obj: Allocated<AnyObject> = msg_send![cls, alloc];
            msg_send![obj, initWithAudioUnit: self.unit]
        };
        Ok(View {
            view: view.ok_or("no generic view")?,
            _controller: None,
            kind: ViewKind::Generic,
        })
    }
}

/// The view of the controller `raw` (a reference the completion took,
/// adopted here).
fn controller_view(raw: usize) -> Result<View, String> {
    // SAFETY: `raw` is the reference taken in the completion, handed over
    // once by `Reply::poll`.
    let vc = unsafe { Retained::from_raw(raw as *mut AnyObject) }.ok_or("no view controller")?;
    // SAFETY: an `NSViewController`'s `view` is a retained-by-it NSView.
    let view: Option<Retained<AnyObject>> = unsafe { msg_send![&vc, view] };
    Ok(View {
        view: view.ok_or("the view controller has no view")?,
        _controller: Some(vc),
        kind: ViewKind::Controller,
    })
}

impl View {
    /// Adds the view to `parent` (an `NSView *` the caller keeps alive while
    /// it is shown) at the origin (the bottom-left of an unflipped parent); returns its size in points.
    pub(crate) fn attach(&self, parent: *mut c_void) -> Result<(u32, u32), String> {
        if MainThreadMarker::new().is_none() {
            return Err("plugin editors open on the main thread only".into());
        }
        let parent = parent.cast::<AnyObject>();
        // SAFETY: `parent` is a live `NSView` (the `ParentView` contract);
        // the view is ours.
        unsafe {
            let parent = parent.as_ref().ok_or("no parent view")?;
            let _: () = msg_send![parent, addSubview: &*self.view];
            let _: () = msg_send![&*self.view, setFrameOrigin: CGPoint { x: 0.0, y: 0.0 }];
        }
        Ok(self.size())
    }

    /// The view's address, which tells one view from another in the
    /// plug-in trace.
    pub(crate) fn addr(&self) -> usize {
        Retained::as_ptr(&self.view).addr()
    }

    /// A view for tests that never attach it: a plain `NSObject` (its
    /// drop removes nothing off the main thread, where unit tests run).
    #[cfg(test)]
    pub(crate) fn stand_in() -> View {
        let cls = AnyClass::get(c"NSObject").expect("NSObject exists");
        // SAFETY: `+new` of NSObject returns an owned object.
        let view: Retained<AnyObject> = unsafe { msg_send![cls, new] };
        View {
            view,
            _controller: None,
            kind: ViewKind::Generic,
        }
    }

    /// The view's Objective-C class name.
    pub(crate) fn class_name(&self) -> String {
        self.view.class().name().to_string_lossy().into_owned()
    }

    /// The view's size in points.
    pub(crate) fn size(&self) -> (u32, u32) {
        // SAFETY: `frame` of a live view.
        let f: CGRect = unsafe { msg_send![&*self.view, frame] };
        (
            f.size.width.round().max(1.0) as u32,
            f.size.height.round().max(1.0) as u32,
        )
    }
}

/// The last view an editor showed, for the trace's `same-view-as-last`
/// (kept only while the trace is on): held weakly, so it never keeps a
/// closed view alive, and a freed view reads as gone. A plug-in that makes
/// a fresh view per open is never taken for one that hands back its cached
/// view, even when the new view lands on the freed one's address.
///
/// A weak reference to an object whose class refuses them
/// (`allowsWeakReference` NO) is a fatal runtime error, and a plug-in's
/// view may be any class: such a view is never held, and the answer is
/// unknown. Main thread only.
#[derive(Debug, Default)]
pub(crate) enum LastView {
    /// No view shown yet.
    #[default]
    None,
    /// The view shown last.
    Shown(Weak<AnyObject>),
    /// The view shown last refused weak references.
    Unknown,
}

impl LastView {
    /// Whether `v` is the view shown last; `None` when that cannot be
    /// told (either view refuses weak references).
    pub(crate) fn same(&self, v: &View) -> Option<bool> {
        self.same_object(&v.view)
    }

    /// Remembers `v` as the view shown last (weakly, when it allows it).
    pub(crate) fn remember(&mut self, v: &View) {
        self.remember_object(&v.view);
    }

    fn same_object(&self, o: &AnyObject) -> Option<bool> {
        if !allows_weak(o) {
            return None;
        }
        match self {
            LastView::None => Some(false),
            LastView::Unknown => None,
            LastView::Shown(w) => Some(w.load().is_some_and(|last| ptr::eq(&*last, o))),
        }
    }

    fn remember_object(&mut self, o: &Retained<AnyObject>) {
        *self = if allows_weak(o) {
            LastView::Shown(Weak::from_retained(o))
        } else {
            LastView::Unknown
        };
    }
}

/// Whether a weak reference to `o` may be formed: its class answers
/// `allowsWeakReference`, and answers YES. The runtime aborts the process
/// on a weak reference to an object that answers NO.
fn allows_weak(o: &AnyObject) -> bool {
    // SAFETY: `respondsToSelector:` is NSObject protocol, which every
    // object VizDAW gets here (an NSView or a test object) implements;
    // `allowsWeakReference` is sent only when the object responds to it,
    // and both return a BOOL.
    unsafe {
        let responds: bool = msg_send![o, respondsToSelector: objc2::sel!(allowsWeakReference)];
        responds && msg_send![o, allowsWeakReference]
    }
}

impl Drop for View {
    fn drop(&mut self) {
        if MainThreadMarker::new().is_some() {
            // SAFETY: removing a live view from its parent (a no-op when it
            // has none).
            unsafe {
                let _: () = msg_send![&*self.view, removeFromSuperview];
            }
        }
    }
}

/// What a `kAudioUnitProperty_OfflineRender` set's status means (plan 5f-2
/// Rulings T3-1, T3-2).
fn offline_answer(status: i32) -> OfflineRender {
    match status {
        0 => OfflineRender::Taken,
        // The unit has no such property, or has it read-only: it renders
        // the same either way (Rulings T3-1, T3-2; Apple's effects on
        // macOS 26).
        s if s == kAudioUnitErr_InvalidProperty || s == kAudioUnitErr_PropertyNotWritable => {
            OfflineRender::NoOfflineMode
        }
        // Anything else (a bad value, initialized when it wanted not to
        // be): it has the mode and did not take it, so the bounce reports
        // it.
        _ => OfflineRender::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `same-view-as-last` (Task 1 fix round 1): the view shown last, still
    /// alive, is the same view; once it is freed, a new view is never it,
    /// even when the allocator gives the new one the freed address.
    #[test]
    fn a_freed_last_view_is_not_the_same_view_even_at_its_address() {
        let cls = AnyClass::get(c"NSObject").unwrap();
        // SAFETY: `+new` of NSObject returns an owned object.
        let new = || -> Retained<AnyObject> { unsafe { msg_send![cls, new] } };
        let mut last = LastView::default();
        let a = new();
        last.remember_object(&a);
        assert_eq!(last.same_object(&a), Some(true), "the live view shown last");
        let addr = Retained::as_ptr(&a).addr();
        drop(a);
        // New objects, all kept, until one lands on the freed address.
        let mut held = Vec::new();
        let mut reused = None;
        for _ in 0..10_000 {
            let o = new();
            if Retained::as_ptr(&o).addr() == addr {
                reused = Some(o);
                break;
            }
            held.push(o);
        }
        let was_reused = reused.is_some();
        let b = reused.unwrap_or_else(new);
        assert_eq!(
            last.same_object(&b),
            Some(false),
            "a new view is not the freed one (address reused: {was_reused})"
        );
    }

    /// Task 1 fix round 2: a weak reference to an object whose class
    /// refuses them (`allowsWeakReference` NO) is a fatal runtime error,
    /// and a plug-in's view may be such a class. It is never remembered,
    /// and the answer is unknown, whichever side refused.
    #[test]
    fn a_view_that_refuses_weak_references_is_not_remembered_and_reads_unknown() {
        objc2::define_class!(
            // SAFETY: NSObject has no subclassing requirements, and the
            // class does not implement `Drop`.
            #[unsafe(super(objc2::runtime::NSObject))]
            #[name = "VizDAWTestRefusesWeakReferences"]
            struct RefusesWeak;

            impl RefusesWeak {
                #[unsafe(method(allowsWeakReference))]
                fn allows_weak_reference(&self) -> bool {
                    false
                }
            }
        );
        let refusing = <RefusesWeak as objc2::ClassType>::class();
        let plain = AnyClass::get(c"NSObject").unwrap();
        // SAFETY: `+new` returns an owned object of each class.
        let new = |cls: &AnyClass| -> Retained<AnyObject> { unsafe { msg_send![cls, new] } };
        let r = new(refusing);
        let mut last = LastView::default();
        last.remember_object(&r);
        assert_eq!(last.same_object(&r), None, "a refusing view last: unknown");
        let p = new(plain);
        assert_eq!(last.same_object(&p), None, "after a refusing view: unknown");
        last.remember_object(&p);
        assert_eq!(last.same_object(&p), Some(true));
        assert_eq!(last.same_object(&r), None, "a refusing view now: unknown");
    }

    /// The AU v3 view-controller request (D3): nothing waits; the reply is
    /// polled until answered or out of time, and a late controller is not
    /// kept.
    #[test]
    fn a_view_controller_reply_is_polled_not_waited_for() {
        let t0 = Instant::now();
        let until = t0 + Duration::from_secs(3);
        let mut r = Reply::default();
        assert_eq!(r.poll(t0, until), Poll::Waiting);
        assert!(r.answer(Some(0x10)));
        assert_eq!(r.poll(t0, until), Poll::Answered(Some(0x10)));
        assert_eq!(r.poll(t0, until), Poll::Answered(None), "taken once");
        // A nil answer.
        let mut r = Reply::default();
        assert!(r.answer(None));
        assert_eq!(r.poll(t0, until), Poll::Answered(None));
        // Out of time: abandoned, and a late controller is refused.
        let mut r = Reply::default();
        assert_eq!(r.poll(until, until), Poll::TimedOut);
        assert!(!r.answer(Some(0x20)));
        assert_eq!(r.abandon(), None);
        // Closed while waiting, answered after: refused; answered before
        // the close but never taken: handed back to release.
        let mut r = Reply::default();
        assert_eq!(r.abandon(), None);
        assert!(!r.answer(Some(0x30)));
        let mut r = Reply::default();
        assert!(r.answer(Some(0x40)));
        assert_eq!(r.abandon(), Some(0x40));
    }

    /// Final review M3: the request keeps its completion block alive (one
    /// reference of ours) until it is dropped, whether or not the unit
    /// copied the block.
    #[test]
    fn a_view_request_keeps_its_completion_until_dropped() {
        let held = Arc::new(());
        let inside = Arc::clone(&held);
        let block = RcBlock::new(move |_vc: *mut AnyObject| {
            let _ = &inside;
        });
        let reply = Arc::new(Mutex::new(Reply::default()));
        let r = ViewRequest::new(reply, Instant::now(), block);
        assert_eq!(
            Arc::strong_count(&held),
            2,
            "the block lives with the request"
        );
        drop(r);
        assert_eq!(Arc::strong_count(&held), 1, "released with the request");
    }

    /// Ruling T3-2: a read-only OfflineRender property is no offline mode,
    /// not a refusal.
    #[test]
    fn offline_render_statuses_map_to_answers() {
        assert_eq!(offline_answer(0), OfflineRender::Taken);
        assert_eq!(
            offline_answer(kAudioUnitErr_InvalidProperty),
            OfflineRender::NoOfflineMode
        );
        assert_eq!(
            offline_answer(kAudioUnitErr_PropertyNotWritable),
            OfflineRender::NoOfflineMode
        );
        assert_eq!(
            offline_answer(objc2_audio_toolbox::kAudioUnitErr_InvalidPropertyValue),
            OfflineRender::Refused
        );
    }
}
