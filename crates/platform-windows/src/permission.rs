//! The microphone privacy setting on Windows. Desktop apps are never
//! prompted: the setting only allows or blocks them, so there is nothing
//! to ask. The names are `platform_linux::permission`'s.

/// Whether audio input may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicAccess {
    /// It may.
    Granted,
    /// It may not: input reads silence.
    Denied,
    /// Not asked yet. Never answered on Windows.
    Undetermined,
}

/// What the input says when it is refused.
pub const DENIED_MESSAGE: &str = "VizDAW may not use audio input. Turn on microphone access for desktop apps in Windows Settings › Privacy & security › Microphone.";

/// The access for the `Value` strings read from the consent store (`None`
/// for a missing one): any `"Deny"` is [`MicAccess::Denied`], otherwise
/// [`MicAccess::Granted`].
pub fn access_from(values: &[Option<&str>]) -> MicAccess {
    if values.iter().flatten().any(|v| *v == "Deny") {
        MicAccess::Denied
    } else {
        MicAccess::Granted
    }
}

/// The access now, from the consent store: the user's `microphone` key,
/// its `NonPackaged` subkey (desktop apps) and the machine's key.
#[cfg(windows)]
pub fn microphone() -> MicAccess {
    use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let nonpackaged = format!(r"{KEY}\NonPackaged");
    let read = |root: HKEY, key: &str| consent_value(root, key);
    let values = [
        read(HKEY_CURRENT_USER, KEY),
        read(HKEY_CURRENT_USER, &nonpackaged),
        read(HKEY_LOCAL_MACHINE, KEY),
    ];
    let refs: Vec<Option<&str>> = values.iter().map(Option::as_deref).collect();
    access_from(&refs)
}

/// The `Value` string of `root\key`; `None` when missing or unreadable.
#[cfg(windows)]
fn consent_value(root: windows::Win32::System::Registry::HKEY, key: &str) -> Option<String> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::{HSTRING, w};
    let key = HSTRING::from(key);
    let mut buf = [0u16; 64];
    let mut bytes = u32::try_from(std::mem::size_of_val(&buf)).unwrap_or(0);
    // SAFETY: `buf` is writable for `bytes` bytes, which the call updates
    // to what it wrote; `key` and the value name are NUL-terminated.
    let rc = unsafe {
        RegGetValueW(
            root,
            &key,
            w!("Value"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let units = usize::try_from(bytes).ok()? / 2;
    let text = buf.get(..units.min(buf.len()))?;
    let text = text.split(|&u| u == 0).next()?;
    Some(String::from_utf16_lossy(text))
}

/// Asks for access: Windows never asks a desktop app, so this is
/// [`microphone`].
#[cfg(windows)]
pub fn request_microphone(_limit: std::time::Duration) -> MicAccess {
    microphone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_deny_is_denied() {
        assert_eq!(access_from(&[None, None, None]), MicAccess::Granted);
        assert_eq!(access_from(&[]), MicAccess::Granted);
        assert_eq!(
            access_from(&[Some("Allow"), Some("Deny"), None]),
            MicAccess::Denied
        );
        assert_eq!(
            access_from(&[Some("Allow"), Some("Allow"), Some("Deny")]),
            MicAccess::Denied
        );
        assert!(DENIED_MESSAGE.starts_with("VizDAW may not use audio input."));
    }

    #[cfg(windows)]
    #[test]
    fn the_setting_is_read_and_never_prompts() {
        let a = microphone();
        assert_ne!(a, MicAccess::Undetermined);
        assert_eq!(request_microphone(std::time::Duration::ZERO), a);
    }
}
