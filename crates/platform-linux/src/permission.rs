//! Audio input on Linux: PipeWire asks the user nothing, so VizDAW may
//! always use it. The names are `platform_macos::permission`'s.

/// Whether audio input may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicAccess {
    /// It may.
    Granted,
    /// It may not: input reads silence.
    Denied,
    /// Not asked yet.
    Undetermined,
}

/// The access now: always granted.
pub fn microphone() -> MicAccess {
    MicAccess::Granted
}

/// Asks for access: there is nobody to ask, so it is granted at once.
pub fn request_microphone(_limit: std::time::Duration) -> MicAccess {
    MicAccess::Granted
}

/// What the input says when it is refused. Never on Linux, but the host
/// sets its state through it.
pub const DENIED_MESSAGE: &str = "VizDAW may not use audio input.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_is_always_allowed() {
        assert_eq!(microphone(), MicAccess::Granted);
        assert_eq!(
            request_microphone(std::time::Duration::ZERO),
            MicAccess::Granted
        );
        assert!(DENIED_MESSAGE.starts_with("VizDAW may not use audio input."));
    }
}
