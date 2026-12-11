//! Names Windows would mangle: reserved device names and trailing dots
//! and spaces. Plain Rust, compiled and tested on every system; callers
//! use it under `if cfg!(windows)` so other systems' names never change.

use std::borrow::Cow;

/// Device names Windows reserves, with or without an extension.
const RESERVED: [&str; 32] = [
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM0", "COM1", "COM2", "COM3", "COM4",
    "COM5", "COM6", "COM7", "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2", "LPT3",
    "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// `name` as a Windows file or folder name that is never a device and
/// never loses characters at its end.
///
/// - Each trailing `.` or space becomes `-` (Windows drops them, so two
///   spellings would name one file).
/// - The stem is the part before the first `.`, without its trailing
///   spaces. When it is a reserved name (any case), a `-` goes right
///   after it: `NUL.wav` is `NUL-.wav`.
/// - Everything else is unchanged, and the function is idempotent.
///
/// The text is returned as it came when nothing needs changing.
pub fn windows_safe_name(name: &str) -> Cow<'_, str> {
    let kept = name.trim_end_matches(['.', ' ']);
    let cut = name.len().saturating_sub(kept.len());
    let mut owned: Option<String> = None;
    if cut > 0 {
        let mut s = String::with_capacity(name.len());
        s.push_str(kept);
        s.extend(std::iter::repeat_n('-', cut));
        owned = Some(s);
    }
    let current: &str = owned.as_deref().unwrap_or(name);
    let stem_end = current.find('.').unwrap_or(current.len());
    let stem = current.get(..stem_end).unwrap_or(current);
    let trimmed = stem.trim_end_matches(' ');
    let reserved = RESERVED.iter().any(|r| r.eq_ignore_ascii_case(trimmed));
    if reserved {
        let mut s = String::with_capacity(current.len().saturating_add(1));
        s.push_str(trimmed);
        s.push('-');
        s.push_str(current.get(trimmed.len()..).unwrap_or(""));
        return Cow::Owned(s);
    }
    match owned {
        Some(s) => Cow::Owned(s),
        None => Cow::Borrowed(name),
    }
}
