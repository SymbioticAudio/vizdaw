//! The devices, by `platform_linux::hal`'s names, read through the
//! Windows device enumerator, and why there is no live audio when there is
//! none.

use crate::wasapi::com::read_devices;
use crate::wasapi::model::Devices;
use core_engine::devices::InputDevice;
use core_engine::error::BackendError;

pub use crate::wasapi::backend::WasapiBackend;

/// What [`unavailable`] says when Windows lists no output.
pub const NO_OUTPUT: &str = "Windows reports no audio output device";
/// What [`unavailable`] says when the audio service is not there.
pub const SERVICE_STOPPED: &str = "the Windows audio service is not running";

/// The endpoints now; empty when they cannot be read.
fn devices() -> Devices {
    read_devices().unwrap_or_default()
}

/// Names of every device that plays.
pub fn output_devices() -> Vec<String> {
    devices().outputs().into_iter().map(|d| d.name).collect()
}

/// Names of every device that captures.
pub fn input_devices() -> Vec<String> {
    input_device_list().into_iter().map(|d| d.name).collect()
}

/// Every device that captures, with its stable ID (the endpoint id).
pub fn input_device_list() -> Vec<InputDevice> {
    devices().inputs()
}

/// The input channels of the device `key` names (by endpoint id or a
/// unique name; `None`: the default input) and one name per channel, as an
/// open would give them. An output has none; `None` for a device not there.
pub fn input_channels_of(key: Option<&str>) -> Option<(u32, Vec<String>)> {
    devices().channels_of(key)
}

/// Why there is no live audio now, in the words the user is shown; `None`:
/// there is.
pub fn unavailable() -> Option<String> {
    unavailable_from(read_devices())
}

/// `unavailable` for what reading the devices gave.
fn unavailable_from(read: Result<Devices, BackendError>) -> Option<String> {
    match read {
        Ok(d) if d.outputs().is_empty() => Some(NO_OUTPUT.to_owned()),
        Ok(_) => None,
        Err(_) => Some(SERVICE_STOPPED.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wasapi::model::{Endpoint, Flow};

    #[test]
    fn unavailable_says_why_in_words() {
        assert_eq!(
            unavailable_from(Ok(Devices::default())).as_deref(),
            Some(NO_OUTPUT)
        );
        let why = BackendError::Unavailable(SERVICE_STOPPED.to_owned());
        assert_eq!(unavailable_from(Err(why)).as_deref(), Some(SERVICE_STOPPED));
        let one = Devices {
            endpoints: vec![Endpoint {
                id: "r1".into(),
                name: "Speakers".into(),
                flow: Flow::Render,
                channels: 2,
                channel_mask: 3,
                active: true,
            }],
            ..Devices::default()
        };
        assert_eq!(unavailable_from(Ok(one)), None);
    }
}
