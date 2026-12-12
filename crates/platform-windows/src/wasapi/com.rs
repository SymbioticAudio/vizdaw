//! The COM side of the device model: COM on a thread, the endpoints Windows
//! lists read into a [`Devices`], the mix format of an endpoint, and the
//! listener that turns Windows' endpoint notifications into [`Notice`]s.

use super::model::{Devices, Endpoint, Flow, Notice};
use crate::hal::SERVICE_STOPPED;
use core_engine::error::BackendError;
use std::marker::PhantomData;
use std::sync::Mutex;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Media::Audio::{
    AUDCLNT_E_SERVICE_NOT_RUNNING, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
    IAudioClient, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture,
    eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CO_MTA_USAGE_COOKIE, COINIT_MULTITHREADED, CoCreateInstance, CoDecrementMTAUsage,
    CoIncrementMTAUsage, CoInitializeEx, CoTaskMemFree, CoUninitialize, STGM_READ,
};
use windows::core::{HRESULT, PCWSTR, PWSTR, implement};

/// `WAVE_FORMAT_EXTENSIBLE`.
pub const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
/// The bytes a `WAVEFORMATEXTENSIBLE` adds to its `WAVEFORMATEX`.
const EXTENSIBLE_EXTRA: u16 = 22;
/// `E_NOTFOUND` (`HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`): no default endpoint.
const E_NOTFOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);
/// The notices the ring holds between two `poll_events`.
pub const NOTICES: usize = 64;

/// COM on this thread, in the multithreaded apartment, until it is dropped.
/// A thread already in a single-threaded apartment keeps it: COM is usable
/// there and is not ours to end.
#[derive(Debug)]
pub struct Com {
    /// `CoUninitialize` is owed.
    owed: bool,
    /// Per thread: never sent.
    _thread: PhantomData<*const ()>,
}

impl Com {
    /// Initializes COM on the calling thread.
    pub fn init() -> Result<Com, BackendError> {
        // SAFETY: no reserved pointer; paired with `CoUninitialize` in
        // `drop` on this same thread (the guard is not `Send`).
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Com {
                owed: false,
                _thread: PhantomData,
            });
        }
        if hr.is_err() {
            return Err(os("CoInitializeEx", hr));
        }
        Ok(Com {
            owed: true,
            _thread: PhantomData,
        })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.owed {
            // SAFETY: `CoInitializeEx` succeeded on this thread in `init`.
            unsafe { CoUninitialize() };
        }
    }
}

/// The multithreaded apartment kept alive while it is held, so that the
/// COM objects of a stream stay usable from any thread (as the implicit
/// MTA) after the thread that made them has ended COM.
#[derive(Debug)]
pub struct MtaUsage(CO_MTA_USAGE_COOKIE);

// SAFETY: the cookie is an opaque token that `CoDecrementMTAUsage` accepts
// on any thread.
unsafe impl Send for MtaUsage {}

impl MtaUsage {
    /// Keeps the MTA alive.
    pub fn hold() -> Result<MtaUsage, BackendError> {
        // SAFETY: no arguments; the cookie is released in `drop`.
        unsafe { CoIncrementMTAUsage() }
            .map(MtaUsage)
            .map_err(|e| os("CoIncrementMTAUsage", e.code()))
    }
}

impl Drop for MtaUsage {
    fn drop(&mut self) {
        // SAFETY: the cookie came from `CoIncrementMTAUsage` and is released
        // once.
        let _ = unsafe { CoDecrementMTAUsage(self.0) };
    }
}

/// An OS error, by its `HRESULT`.
pub fn os(call: &'static str, hr: HRESULT) -> BackendError {
    BackendError::Os { call, status: hr.0 }
}

/// What a failed call to the device API means: the audio service is not
/// running, or `call` failed.
pub fn failed(call: &'static str, e: &windows::core::Error) -> BackendError {
    if e.code() == AUDCLNT_E_SERVICE_NOT_RUNNING {
        BackendError::Unavailable(SERVICE_STOPPED.to_owned())
    } else {
        os(call, e.code())
    }
}

/// The device enumerator; COM must be initialized on this thread. A failed
/// one means the audio service is not there.
pub fn enumerator() -> Result<IMMDeviceEnumerator, BackendError> {
    // SAFETY: COM is initialized on this thread (the caller's `Com`); the
    // class id is a constant.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|_| BackendError::Unavailable(SERVICE_STOPPED.to_owned()))
}

/// A string COM allocated, as a `String`, freed.
fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a non-null, NUL-terminated string from COM, freed once here
    // after it is read.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast_const().cast()));
        s
    }
}

/// The endpoint's id.
pub fn device_id(device: &IMMDevice) -> Result<String, BackendError> {
    // SAFETY: a live device; the id is ours to free (`take_pwstr`).
    let id = unsafe { device.GetId() }.map_err(|e| failed("IMMDevice::GetId", &e))?;
    Ok(take_pwstr(id))
}

/// The name Windows shows for `device`; `None` if it has none.
fn friendly_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: a live device, opened for reading.
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let key: *const PROPERTYKEY = &PKEY_Device_FriendlyName;
    // SAFETY: `key` points to a constant for the call.
    let mut value = unsafe { store.GetValue(key) }.ok()?;
    // SAFETY: `value` is the store's answer, read then cleared once.
    let name = unsafe { PropVariantToStringAlloc(&value) }
        .ok()
        .map(take_pwstr);
    // SAFETY: as above; it is not used after.
    let _ = unsafe { PropVariantClear(&mut value) };
    name.filter(|n| !n.is_empty())
}

/// An endpoint's mix format: its rate, channels and channel mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixFormat {
    /// Frames per second.
    pub rate: u32,
    /// Channels.
    pub channels: u32,
    /// `dwChannelMask`, 0 when the format has none.
    pub mask: u32,
}

/// What `client` mixes at.
pub fn mix_format(client: &IAudioClient) -> Result<MixFormat, BackendError> {
    // SAFETY: a live client; the format is COM's to free, below.
    let fmt = unsafe { client.GetMixFormat() }.map_err(|e| failed("GetMixFormat", &e))?;
    if fmt.is_null() {
        return Err(os("GetMixFormat", HRESULT(-1)));
    }
    // SAFETY: `fmt` is a `WAVEFORMATEX` (packed, so read unaligned); when
    // it says it is extensible and long enough, it is a
    // `WAVEFORMATEXTENSIBLE`. Freed once, after reading.
    let mix = unsafe {
        let ex: WAVEFORMATEX = std::ptr::read_unaligned(fmt);
        let mask = if ex.wFormatTag == WAVE_FORMAT_EXTENSIBLE && ex.cbSize >= EXTENSIBLE_EXTRA {
            let ext: WAVEFORMATEXTENSIBLE = std::ptr::read_unaligned(fmt.cast());
            ext.dwChannelMask
        } else {
            0
        };
        CoTaskMemFree(Some(fmt.cast_const().cast()));
        MixFormat {
            rate: ex.nSamplesPerSec,
            channels: u32::from(ex.nChannels),
            mask,
        }
    };
    Ok(mix)
}

/// A client for `device`.
pub fn activate(device: &IMMDevice) -> Result<IAudioClient, BackendError> {
    // SAFETY: a live device; no activation parameters.
    unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }
        .map_err(|e| failed("IMMDevice::Activate", &e))
}

fn data_flow(flow: Flow) -> EDataFlow {
    match flow {
        Flow::Render => eRender,
        Flow::Capture => eCapture,
    }
}

/// The active endpoints of `flow`.
fn endpoints(en: &IMMDeviceEnumerator, flow: Flow) -> Result<Vec<Endpoint>, BackendError> {
    // SAFETY: a live enumerator.
    let list = unsafe { en.EnumAudioEndpoints(data_flow(flow), DEVICE_STATE_ACTIVE) }
        .map_err(|_| BackendError::Unavailable(SERVICE_STOPPED.to_owned()))?;
    // SAFETY: a live collection.
    let count = unsafe { list.GetCount() }.map_err(|e| failed("GetCount", &e))?;
    let mut found = Vec::new();
    for k in 0..count {
        // SAFETY: `k` is below the count.
        let Ok(device) = (unsafe { list.Item(k) }) else {
            continue;
        };
        // A device going away as it is read is left out.
        let Ok(id) = device_id(&device) else {
            continue;
        };
        let name = friendly_name(&device).unwrap_or_else(|| id.clone());
        // A device that cannot say its format has no channels to offer.
        let mix = match activate(&device).and_then(|c| mix_format(&c)) {
            Ok(mix) => mix,
            Err(e @ BackendError::Unavailable(_)) => return Err(e),
            Err(_) => MixFormat {
                rate: 0,
                channels: 0,
                mask: 0,
            },
        };
        found.push(Endpoint {
            id,
            name,
            flow,
            channels: mix.channels,
            channel_mask: mix.mask,
            active: true,
        });
    }
    Ok(found)
}

/// The default endpoint of `flow`'s id; `None` when there is none.
fn default_id(en: &IMMDeviceEnumerator, flow: Flow) -> Result<Option<String>, BackendError> {
    // SAFETY: a live enumerator.
    match unsafe { en.GetDefaultAudioEndpoint(data_flow(flow), eConsole) } {
        Ok(device) => Ok(device_id(&device).ok()),
        Err(e) if e.code() == AUDCLNT_E_SERVICE_NOT_RUNNING => {
            Err(BackendError::Unavailable(SERVICE_STOPPED.to_owned()))
        }
        // There is no default endpoint of this flow.
        Err(e) if e.code() == E_NOTFOUND => Ok(None),
        // Any other failure: no default to follow either.
        Err(_) => Ok(None),
    }
}

/// The endpoints and the defaults, through `en`.
pub fn read_devices_with(en: &IMMDeviceEnumerator) -> Result<Devices, BackendError> {
    let mut found = endpoints(en, Flow::Render)?;
    found.extend(endpoints(en, Flow::Capture)?);
    Ok(Devices {
        endpoints: found,
        default_render: default_id(en, Flow::Render)?,
        default_capture: default_id(en, Flow::Capture)?,
    })
}

/// The endpoints Windows lists now, and the defaults, read in the MTA.
pub fn read_devices() -> Result<Devices, BackendError> {
    in_mta(|| read_devices_with(&enumerator()?))
}

/// Runs `f` on a short-lived thread of its own that is in the MTA, so the
/// COM objects it makes are the MTA's whatever apartment the caller is in
/// (a UI thread is often in an STA). What it returns must not need COM
/// once that thread ends, unless an [`MtaUsage`] it holds keeps the MTA.
pub fn in_mta<T: Send>(
    f: impl FnOnce() -> Result<T, BackendError> + Send,
) -> Result<T, BackendError> {
    std::thread::scope(|scope| {
        let helper = std::thread::Builder::new()
            .name("vizdaw-wasapi-com".into())
            .spawn_scoped(scope, || {
                // A new thread is in no apartment yet: this joins the MTA.
                let com = Com::init()?;
                let done = f();
                drop(com);
                done
            })
            .map_err(|_| os("spawn vizdaw-wasapi-com", HRESULT(-1)))?;
        helper
            .join()
            .unwrap_or_else(|_| Err(os("vizdaw-wasapi-com", HRESULT(-1))))
    })
}

/// Drops `held` (COM objects of the MTA) on an MTA thread. Should that
/// thread not start, they are dropped here, as a last resort.
pub fn drop_in_mta<T: Send>(held: T) {
    let _ = in_mta(move || {
        drop(held);
        Ok(())
    });
}

/// The endpoint notifications, as [`Notice`]s pushed into a ring that
/// `poll_events` drains. The callbacks never call into COM.
#[implement(IMMNotificationClient)]
struct Listener {
    /// The ring's write end. Windows may call back on several threads at
    /// once; none of them is the render thread.
    ring: Mutex<rtrb::Producer<Notice>>,
}

impl Listener {
    /// A listener and the read end of its ring.
    fn make() -> (IMMNotificationClient, rtrb::Consumer<Notice>) {
        let (tx, rx) = rtrb::RingBuffer::new(NOTICES);
        let listener = Listener {
            ring: Mutex::new(tx),
        };
        (listener.into(), rx)
    }

    /// Pushes `n`; when the ring is full it is dropped.
    fn push(&self, n: Notice) {
        if let Ok(mut ring) = self.ring.lock() {
            let _ = ring.push(n);
        }
    }
}

/// A notification's device id, as a `String`.
fn id_of(id: &PCWSTR) -> String {
    if id.is_null() {
        return String::new();
    }
    // SAFETY: a non-null, NUL-terminated string Windows passes for the
    // call; read only.
    unsafe { id.to_string() }.unwrap_or_default()
}

impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(
        &self,
        pwstrdeviceid: &PCWSTR,
        dwnewstate: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        self.push(Notice::StateChanged {
            id: id_of(pwstrdeviceid),
            active: dwnewstate == DEVICE_STATE_ACTIVE,
        });
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        self.push(Notice::Removed(id_of(pwstrdeviceid)));
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> windows::core::Result<()> {
        // Windows calls once per role; the console role is the one we open.
        if role == eConsole {
            if flow == eRender {
                self.push(Notice::DefaultChanged(Flow::Render));
            } else if flow == eCapture {
                self.push(Notice::DefaultChanged(Flow::Capture));
            }
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// A listener registered with an enumerator, unregistered when dropped.
pub struct Registration {
    en: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

// SAFETY: the enumerator is made in the MTA (`open_stream` runs on an
// `in_mta` thread) and the registration is dropped on an `in_mta` thread
// (`Open`'s drop), so only MTA threads call or release it; the stream's
// `MtaUsage` keeps the MTA alive in between. The listener is ours, keeps its
// state behind a mutex and is called by Windows on its own threads.
unsafe impl Send for Registration {}

impl std::fmt::Debug for Registration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registration").finish_non_exhaustive()
    }
}

impl Registration {
    /// Registers a new listener with `en`; the read end of its ring.
    pub fn register(
        en: &IMMDeviceEnumerator,
    ) -> Result<(Registration, rtrb::Consumer<Notice>), BackendError> {
        let (client, rx) = Listener::make();
        // SAFETY: a live enumerator and listener; unregistered in `drop`.
        unsafe { en.RegisterEndpointNotificationCallback(&client) }
            .map_err(|e| failed("RegisterEndpointNotificationCallback", &e))?;
        let reg = Registration {
            en: en.clone(),
            client,
        };
        Ok((reg, rx))
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: registered in `register` with this enumerator.
        let _ = unsafe { self.en.UnregisterEndpointNotificationCallback(&self.client) };
    }
}
